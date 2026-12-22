#if os(macOS)
import Observation
import SwiftUI

/// One message, read as Meadow's document lays it out (#44): its chips and subject, the aside (the summary and the
/// cards), the message, the reply box, and what is up next. The reader scrolls as one, as the page's does.
struct MessageReader: View {
    let core: Core
    let copy: MailCopy
    let opened: API.MessageOpened
    let row: API.FolderRow?
    let prefs: ReadingPrefs
    let mine: Set<String>
    /// The window, for the account's name and colour, the folder's chips and what is up next: none in a test that
    /// draws a reader alone, nor in a message's own window, which names them by `mailbox`.
    var app: MailApp?
    var mailbox: Mailbox?

    var body: some View {
        let context = ReaderContext(core: core, copy: copy, opened: opened, row: row, conversation: nil)
        let place = DocumentPlace.of(app: app, mailbox: mailbox, copy: copy, needsYou: row?.needsYou ?? false,
                                     replied: false)
        PaneDocument(chips: place.chips, subject: opened.subject.flatMap { $0.isEmpty ? nil : $0 } ?? "(no subject)",
                     measure: prefs.measure(for: opened)) {
            DocumentAside(context: context, opened: opened, filed: place.filed, lane: place.lane, write: place.write,
                          allMail: place.allMail, mine: mine)
        } main: {
            MessageArticle(core: core, copy: copy, opened: opened, context: context, prefs: prefs, mine: mine,
                           when: row?.when, account: account(place))
            if opened.isDraft != true, place.offersReply {
                ReplyBox(copy: copy,
                         words: ReplyBoxWords(answering: opened, mine: mine, following: place.role == "sent"),
                         me: place.me,
                         quick: QuickReply.offered(to: opened.fromAddr, mine: mine, isJunk: row?.isJunk ?? false,
                                                   bucket: row?.bucket),
                         keyed: Self.showsReplyKey(app: app, mailbox: mailbox))
            }
            if let app { UpNext(app: app, inTrash: place.role == "trash") }
        }
    }

    @Environment(\.meadow) private var meadow

    /// Whether the reply box shows R, the key that opens it: under the mail window's pane, and in a message's own
    /// window (its mailbox, and no mail window around it) while the single keys are on, as r replies there too.
    static func showsReplyKey(app: MailApp?, mailbox: Mailbox?) -> Bool {
        app != nil || mailbox?.singleKeys != false
    }

    private func account(_ place: DocumentPlace) -> Color? {
        app == nil && mailbox == nil ? nil : meadow.account(place.accountIndex)
    }
}

/// A conversation, as `/api/thread` answers it: its messages oldest first, the latest open, each one's body loaded
/// once it is opened, and the message a reply answers. It is read again as mail changes (`Mailbox.heard`): the message
/// it opened on stays open where it is, and what came since goes under it, closed and unread until it is opened.
@MainActor
@Observable
final class ConversationModel {
    enum Stage: Equatable {
        case loading
        case open(API.Thread)
        case failed(String)
    }

    let account: String
    /// Its id, which arriving mail can change: a conversation it joins to another goes on under the other's.
    private(set) var id: String
    private(set) var stage = Stage.loading
    /// The message it opened on, its latest then, by its key; its latest now, once that one is gone from it.
    private(set) var openedOn: Int?
    /// The messages a person opened here besides, by their keys.
    @ObservationIgnored private var openedHere: Set<Int> = []
    /// The message the reply box last answered here, by its key: a reply to it closed with its words kept is still what
    /// the box goes on with, whatever came since (`Composing.answering`).
    @ObservationIgnored var boxAnswered: Int?
    /// A message of it, by which the server still answers it once its id is another.
    @ObservationIgnored private let key: Int?
    /// A read is on its way, and another is wanted once it is in: an event that comes meanwhile may tell of mail that
    /// read was too early for.
    @ObservationIgnored private var asking = false
    @ObservationIgnored private var wanted = false
    @ObservationIgnored private let routes: any Routes
    /// The profile the digest says MailMind runs with, asked as a member opens: nil until it has said.
    @ObservationIgnored private let profile: @MainActor () -> String?
    /// A member was marked read as it opened: the window's list and counts say so.
    @ObservationIgnored private let marked: @MainActor (MailCopy) -> Void

    init(routes: any Routes, account: String, id: String, key: Int? = nil,
         profile: @escaping @MainActor () -> String?, marked: @escaping @MainActor (MailCopy) -> Void = { _ in })
    {
        self.routes = routes
        self.account = account
        self.id = id
        self.key = key
        self.profile = profile
        self.marked = marked
    }

    /// Read the conversation, named as the route names it (`thread_id`), as the page and the mailbox's verbs ask it.
    func load() async {
        guard !asking else {
            wanted = true
            return
        }
        asking = true
        defer { asking = false }
        repeat {
            wanted = false
            await read()
        } while wanted && !Task.isCancelled
    }

    /// Mail changed: read it again, in place.
    func readAgain() {
        Task { await load() }
    }

    /// One read of it. What a person is reading stays where a read again fails, or finds none of it left on the server.
    private func read() async {
        do {
            var thread = try await routes.get(API.Get.Thread.self,
                                              ["account": account, "thread_id": id, "key": key.map { String($0) }])
            if case .open(let was) = stage, !was.items.isEmpty {
                if thread.items.isEmpty { return }
                thread.items = readOn(was.items, thread.items)
            }
            if id != thread.threadId { id = thread.threadId }
            if stage != .open(thread) { stage = .open(thread) }
            if !members.contains(where: { $0.key == openedOn }) { openedOn = members.last?.key }
        } catch {
            if case .open = stage { return }
            stage = .failed(said(error))
        }
    }

    /// What the server has of it `now`, with each message of `was` a person has open here that it has no more (filed or
    /// deleted on another device), where it stood. A draft isn't kept once it is gone: it was sent, or thrown away.
    private func readOn(_ was: [API.ThreadMessage], _ now: [API.ThreadMessage]) -> [API.ThreadMessage] {
        let here = Set(now.map(\.key))
        var out = now
        for (at, member) in was.enumerated() where !here.contains(member.key) {
            guard member.key == openedOn || openedHere.contains(member.key), !member.draft else { continue }
            let shown = Set(out.map(\.key))
            let before = was[..<at].last { shown.contains($0.key) }
            let place = before.flatMap { earlier in out.firstIndex { $0.key == earlier.key } }.map { $0 + 1 } ?? 0
            out.insert(member, at: place)
        }
        return out
    }

    /// A person opened `member`, closed until then: it stays while the conversation does.
    func opened(_ member: API.ThreadMessage) {
        openedHere.insert(member.key)
    }

    /// Whether the conversation `id` of `account` is this one, open: by the id it has, or by the message `key` of it,
    /// which goes on under `id` since arriving mail joined the two.
    func goesOn(as id: String, of account: String, holding key: Int?) -> Bool {
        guard case .open = stage, self.account == account else { return false }
        if self.id == id { return true }
        guard let key, members.contains(where: { $0.key == key }) else { return false }
        self.id = id
        readAgain()
        return true
    }

    /// A member's body, as `/api/message/body` opens it.
    func body(_ member: API.ThreadMessage) async throws -> API.MessageBodyAnswer {
        try await routes.get(API.Get.MessageBody.self,
                             ["key": String(member.key), "folder": member.folder, "uid": String(member.uid)])
    }

    /// Mark a member read as it opens, if it isn't and the profile lets opening mark it (`MarksOpened`).
    func markRead(_ member: API.ThreadMessage) async {
        guard !member.seen else { return }
        let copy = MailCopy(member, account: account)
        if await MarksOpened.mark(copy, routes: routes, profile: profile()) { marked(copy) }
    }

    /// Each copy once, as the page's `eachCopyOnce` keeps them.
    var members: [API.ThreadMessage] {
        guard case .open(let thread) = stage else { return [] }
        var seen: Set<String> = []
        return thread.items.filter { seen.insert("\($0.key)\n\($0.folder)\n\($0.uid)").inserted }
    }

    /// The member that stands open: the one it opened on.
    var reading: API.ThreadMessage? {
        members.first { $0.key == openedOn } ?? members.last
    }

    /// The member a reply answers: the latest message that isn't yours, as the server names it.
    var replyMember: API.ThreadMessage? {
        guard case .open(let thread) = stage, let key = thread.replyKey else { return nil }
        return members.first { $0.key == key }
    }

    /// What a reply answers, as a copy.
    var replyTo: MailCopy? {
        replyMember.map { MailCopy($0, account: account) }
    }
}

/// Opening a message marks it read on its own, as the page's `markOpenedRead` does, only once the digest has said
/// MailMind runs with its writes on. Read only would turn each one down with its 409, so nothing is asked, and the
/// row stays as the server has it; nor is anything asked before the profile is known.
@MainActor
enum MarksOpened {
    /// Whether opening a message marks it read under `profile`, the digest's: nil until the digest has said.
    static func marks(_ profile: String?) -> Bool {
        guard let profile else { return false }
        return profile != "read-only"
    }

    /// Mark `copy` read as it opens, where `profile` lets it: whether the server took it, so what shows it can say so.
    @discardableResult
    static func mark(_ copy: MailCopy, routes: any OverLimitRoutes, profile: String?) async -> Bool {
        guard marks(profile) else { return false }
        return (try? await routes.post(API.Post.Seen.self, API.SeenBody(folder: copy.folder, key: copy.key, seen: true,
                                                                        uid: copy.uid))) != nil
    }
}

extension MailCopy {
    /// A conversation's member, as a copy.
    init(_ member: API.ThreadMessage, account: String) {
        key = member.key
        folder = member.folder
        uid = member.uid
        self.account = account
    }
}

/// A conversation read whole: its chips and subject, the aside, the earlier messages a line each, the latest open,
/// a line each for those that came since, then the reply box and what is up next.
struct ConversationReader: View {
    let core: Core
    let model: ConversationModel
    let row: API.FolderRow?
    let prefs: ReadingPrefs
    let mine: Set<String>
    var app: MailApp?
    /// The message open as it opened, which the aside's cards tell of.
    @State private var latest: API.MessageOpened?
    @Environment(\.meadow) private var meadow
    private var composing: Composing { .shared }

    var body: some View {
        switch model.stage {
        case .loading:
            Fetching()
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .failed(let why):
            PaneNote(title: String(localized: "Couldn’t load"), line: why)
        case .open(let thread):
            if let reading = model.reading {
                document(thread, members: model.members, reading: reading)
            } else {
                PaneNote(title: String(localized: "Nothing here."))
            }
        }
    }

    private func document(_ thread: API.Thread, members: [API.ThreadMessage], reading: API.ThreadMessage) -> some View {
        let answering = composing.answering(in: model)
        let answers = answering?.member
        let replyCopy = answering?.copy ?? MailCopy(reading, account: model.account)
        let at = members.firstIndex { $0.key == reading.key } ?? members.count - 1
        let earlier = Array(members[..<at]), since = Array(members[(at + 1)...])
        let conversation = (id: model.id, account: model.account)
        let context = ReaderContext(core: core, copy: replyCopy, opened: nil, row: row, conversation: conversation)
        let place = DocumentPlace.of(app: app, copy: MailCopy(reading, account: model.account),
                                     needsYou: row?.needsYou ?? false, replied: answers?.answered ?? false)
        let subject = row?.subject ?? members.first?.subject ?? ""
        return PaneDocument(chips: place.chips, subject: subject.isEmpty ? "(no subject)" : subject,
                            measure: prefs.measure(for: latest)) {
            DocumentAside(context: context, opened: latest, filed: place.filed, lane: place.lane, write: place.write,
                          allMail: place.allMail, mine: mine)
        } main: {
            if !earlier.isEmpty {
                lines(earlier)
                    .padding(.bottom, 12)
                    .accessibilityElement(children: .contain)
                    .accessibilityLabel("Earlier in this conversation")
            }
            LatestMessage(core: core, model: model, member: reading, row: row, prefs: prefs, mine: mine,
                          colour: app.map { _ in meadow.account(place.accountIndex) }) {
                latest = $0
            }
            .id(reading.key)
            if !since.isEmpty {
                lines(since)
                    .padding(.top, 12)
                    .accessibilityElement(children: .contain)
                    .accessibilityLabel("Since you opened this conversation")
            }
            if let answers, place.offersReply || composing.writes(to: replyCopy) {
                ReplyBox(copy: replyCopy,
                         words: ReplyBoxWords(answering: answers, opened: latest, mine: mine,
                                              following: place.role == "sent"),
                         me: place.me, messages: thread.count,
                         quick: QuickReply.offered(to: answers.fromAddr, mine: mine, isJunk: answers.isJunk,
                                                   bucket: row?.bucket))
                    .id(replyCopy)
                    .onChange(of: replyCopy, initial: true) { model.boxAnswered = answers.key }
            }
            if let app { UpNext(app: app, inTrash: place.role == "trash") }
        }
    }

    /// Messages a line each, which opens where it is.
    private func lines(_ members: [API.ThreadMessage]) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            ForEach(members, id: \.key) { member in
                EarlierMessage(core: core, model: model, member: member, row: row, prefs: prefs, mine: mine)
            }
        }
    }
}

/// The message a conversation opened on, open: its body loaded, and marked read as it opens.
private struct LatestMessage: View {
    let core: Core
    let model: ConversationModel
    let member: API.ThreadMessage
    let row: API.FolderRow?
    let prefs: ReadingPrefs
    let mine: Set<String>
    let colour: Color?
    let loaded: (API.MessageOpened) -> Void
    @State private var opened: API.MessageOpened?
    @State private var problem: String?
    @Environment(\.meadow) private var meadow

    private var copy: MailCopy { MailCopy(member, account: model.account) }

    var body: some View {
        Group {
            if let opened {
                MessageArticle(core: core, copy: copy, opened: opened,
                               context: ReaderContext(core: core, copy: copy, opened: opened, row: row,
                                                      conversation: (model.id, model.account)),
                               prefs: prefs, mine: mine, when: member.when, account: colour)
            } else if let problem {
                Text(problem).font(.meadow(.ui, 13)).foregroundStyle(meadow.ink3).padding(.top, 16)
            } else {
                Fetching(whole: false)
            }
        }
        .task {
            await model.markRead(member)
            guard opened == nil else { return }
            do {
                switch try await model.body(member) {
                case .messageOpened(let read):
                    opened = read
                    loaded(read)
                case .prefetched:
                    problem = String(localized: "Couldn’t load.")
                }
            } catch {
                problem = said(error)
            }
        }
    }
}
#endif
