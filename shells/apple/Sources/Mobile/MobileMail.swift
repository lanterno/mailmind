#if os(iOS)
import SwiftUI

/// All scenes share the encrypted store and its one set of mail workers.
@MainActor @Observable
final class MobileMailStore {
    static let shared = MobileMailStore()
    struct Notice: Equatable {
        let id: UUID
        let text: String
        let subject: String?
        let undoable: Bool
        /// Something that didn't happen: a server's later no to a move, said with a warning rather than a tick.
        let refused: Bool

        init(_ text: String, id: UUID = UUID(), subject: String? = nil, undoable: Bool = false, refused: Bool = false) {
            self.id = id
            self.text = text
            self.subject = subject
            self.undoable = undoable
            self.refused = refused
        }
    }

    var notice: Notice?
    var filing = false
    private(set) var core: Core?
    private(set) var accounts: [API.AccountRow] = []
    private(set) var mailRevision = 0
    private(set) var launchIssue: String?
    private var opening = false
    private var accountRead = 0

    func start() async {
        guard core == nil, !opening else { return }
        opening = true
        defer { opening = false }
        launchIssue = nil
        do {
            let opened = try await Core.open(.ofThisProcess())
            core = opened
            Task { await listen(opened) }
        } catch HostProblem.NotOpened(let why, _) {
            launchIssue = why.localizedCaseInsensitiveContains("keychain")
                ? "MailMind couldn’t open its encrypted mailbox with the device Keychain. Unlock your device and try again."
                : why
        } catch { launchIssue = mobileProblem(error) }
    }

    func reloadAccounts(_ core: Core) async throws {
        accountRead += 1
        let request = accountRead
        let updated = try await core.get(API.Get.Accounts.self).accounts
        if request == accountRead { accounts = updated }
    }

    /// One subscription serves every window for the lifetime of the core. Reconnecting refreshes any missed changes.
    private func listen(_ core: Core) async {
        while !Task.isCancelled {
            do {
                for await event in try await core.events() {
                    // A move answered at the tap that its server refused after: said now, as the page says it, while
                    // the list read again brings its message back.
                    if let refused = OutboxTray.givenBack(event) { notice = .init(refused, refused: true) }
                    if event.name == "hello" || MailApp.refreshesTheList(event) { mailRevision += 1 }
                }
            } catch {
                // The core may temporarily have all of its event listeners in use.
            }
            do { try await Task.sleep(for: .seconds(3)) } catch { return }
        }
    }
}

/// A window's mail list, including its current folder, search, pages, and any error on that window's requests.
@MainActor @Observable
final class MobileMailbox {
    /// The rows read, and of them the ones a verb is taking away, which the list leaves out from the click until the
    /// server has answered and a read since says how they stand (`LeavingRows`).
    private var held: [API.FolderRow] = []
    private var leaving = LeavingRows()
    private var listed = 0
    var rows: [API.FolderRow] { leaving.showing(held) }
    var total: Int { max(0, listed - (held.count - rows.count)) }
    var folder: MobileFolder? {
        didSet { if oldValue != folder { resetListing() } }
    }
    struct Listing: Equatable {
        let folder: MobileFolder?
        let query: String
        var term: String { query.trimmingCharacters(in: .whitespacesAndNewlines) }
    }
    var listing: Listing { Listing(folder: folder, query: query) }
    private var nextOffset = 0
    private(set) var hasMore = false
    private(set) var loading = false
    var query = "" {
        didSet { if oldValue != query { resetListing() } }
    }
    var issue: String?
    private var revision = 0
    private let pageSize = 75

    private func resetListing() {
        revision += 1
        held = []
        listed = 0
        nextOffset = 0
        hasMore = false
        loading = true
    }

    func load(_ core: Core, more: Bool = false) async {
        guard !more || (!loading && hasMore) else { return }
        revision += 1
        let request = revision
        let context = listing
        let target = more ? nextOffset + pageSize : max(nextOffset, pageSize)
        var offset = more ? nextOffset : 0
        var updated = more ? held : []
        let began = leaving.begin()
        var copies = Set(updated.map(MailCopy.init))
        loading = true
        defer { if request == revision { loading = false } }
        do {
            repeat {
                let page = try await readPage(core, context, offset: offset, limit: target - offset)
                guard request == revision, !Task.isCancelled else { return }
                updated.append(contentsOf: page.rows.filter { copies.insert(MailCopy($0)).inserted })
                offset += page.rows.count
                let canContinue = page.more && !page.rows.isEmpty
                if offset >= target || !canContinue {
                    held = updated
                    leaving.read(began: began)
                    nextOffset = offset
                    hasMore = canContinue
                    listed = page.total
                    return
                }
            } while true
        } catch {
            if request == revision && !Task.isCancelled { issue = mobileProblem(error) }
        }
    }

    private func readPage(_ core: Core, _ context: Listing, offset: Int, limit: Int) async throws
        -> (rows: [API.FolderRow], more: Bool, total: Int) {
        if !context.term.isEmpty {
            switch try await core.get(API.Get.Search.self, ["q": context.term, "scope": "all",
                                                       "offset": String(offset), "limit": String(limit)]) {
            case .searchPage(let page):
                return (page.items.map(API.FolderRow.init), page.hasMore, offset + page.items.count)
            case .nothingAsked: return ([], false, 0)
            }
        }
        if let folder = context.folder {
            let result = try await core.get(API.Get.Messages.self, ["account": folder.account, "folder": folder.name,
                                                                    "offset": String(offset), "limit": String(limit)])
            guard case .folderListing(let page) = result else { return ([], false, 0) }
            return (page.items, page.hasMore, page.total)
        }
        let page = try await core.get(API.Get.Inboxes.self, ["offset": String(offset), "limit": String(limit)])
        return (page.items, page.hasMore, page.total)
    }

    func markedRead(_ copy: MailCopy) {
        if let index = held.firstIndex(where: { MailCopy($0) == copy }) {
            held[index].seen = true
        }
    }

    /// `copies` leave the list at a person's click, before the server has answered.
    func leave(_ copies: [MailCopy]) { leaving.leave(copies) }

    /// The server answered: taken, they stay off until the list is read again; refused, they are back now.
    func settle(_ copies: [MailCopy], took: Bool) { leaving.settle(copies, took: took) }

}

private enum MobileTab: Hashable { case inbox, brief, accounts }

struct MobileMail: View {
    private let store = MobileMailStore.shared
    @State private var mailbox = MobileMailbox()
    @State private var tab = MobileTab.inbox
    @State private var selected: MailCopy?
    @State private var path: [MailCopy] = []
    @FocusState private var searchFocused: Bool
    @Environment(\.horizontalSizeClass) private var sizeClass
    private struct ComposeDestination: Identifiable {
        let id = UUID()
        let original: API.MessageOpened?
        var mode: API.ComposeMode = .reply
    }
    @State private var composing: ComposeDestination?
    @State private var choosingMailbox = false
    @State private var moving: API.FolderRow?
    @State private var deleting: API.FolderRow?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.scenePhase) private var phase

    var body: some View {
        Group {
            if let core = store.core {
                TabView(selection: $tab) {
                    Tab("Inbox", systemImage: "tray", value: MobileTab.inbox) { inbox(core) }
                    Tab("Brief", systemImage: "sun.horizon", value: MobileTab.brief) {
                        MobileBrief(core: core) { source in
                            selected = source
                            path = [source]
                            tab = .inbox
                        }
                    }
                    Tab("Accounts", systemImage: "person.crop.circle", value: MobileTab.accounts) {
                        MobileAccounts(core: core) { await refresh(core) }
                    }
                }
                .sheet(item: $composing) { destination in
                    MobileCompose(core: core, accounts: store.accounts, reply: destination.original, mode: destination.mode) {
                        store.notice = .init("Message queued")
                    }
                }
                .task { await refreshAccounts(core) }
                .onChange(of: store.mailRevision) { Task { await mailbox.load(core) } }
                .onChange(of: store.accounts.map(\.email)) { _, addresses in
                    if let folder = mailbox.folder, !addresses.contains(folder.account) { mailbox.folder = nil }
                    if let selected, !addresses.contains(selected.account) { self.selected = nil }
                    path.removeAll { !addresses.contains($0.account) }
                }
                .onChange(of: phase) { _, next in
                    if next == .active { core.woke(); Task { await refresh(core) } }
                }
            } else if let problem = store.launchIssue {
                ContentUnavailableView {
                    Label("Couldn’t open MailMind", systemImage: "envelope.badge")
                } description: { Text(problem) } actions: {
                    Button("Try Again") { Task { await store.start() } }
                }
            } else { ProgressView("Opening MailMind") }
        }
        .tint(.accentColor)
        .task { await store.start() }
        .alert("MailMind", isPresented: Binding(get: { mailbox.issue != nil }, set: { if !$0 { mailbox.issue = nil } })) {
            Button("OK") {}
        } message: { Text(mailbox.issue ?? "") }
    }

    private func inbox(_ core: Core) -> some View {
        Group {
            if sizeClass != .regular {
                NavigationStack(path: $path) {
                    messageList(core)
                        .navigationDestination(for: MailCopy.self) { copy in reader(core, copy) }
                }
            } else {
                NavigationSplitView {
                    messageList(core)
                } detail: {
                    if let selected { reader(core, selected) }
                    else {
                        ContentUnavailableView("Select a message", systemImage: "envelope.open",
                                               description: Text("Choose an email from your inbox to read it here."))
                    }
                }
                .navigationSplitViewStyle(.balanced)
            }
        }
        .sheet(isPresented: $choosingMailbox) {
            MobileFolders(core: core, accounts: store.accounts, current: mailbox.folder, open: { source in
                choosingMailbox = false
                selected = source
                path = [source]
            }) { folder in
                mailbox.folder = folder
                mailbox.query = ""
                selected = nil
                path = []
            }
        }
        .sheet(isPresented: Binding(get: { moving != nil }, set: { if !$0 { moving = nil } })) {
            if let row = moving {
                MobileMove(core: core, row: row) { folder in
                    let id = UUID()
                    let moved = try await core.post(API.Post.Move.self, API.MoveToBody(folder: row.folder, key: row.key,
                        mutationId: id.uuidString, to: folder, uid: row.uid, undoGroup: id.uuidString))
                    if selected == MailCopy(row) { selected = nil }
                    store.notice = .init("Moved to " + folder, id: id, subject: row.subject, undoable: moved.undoable)
                    await mailbox.load(core)
                }
            }
        }
        .confirmationDialog("Move this message to Trash?", isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }),
                            titleVisibility: .visible, presenting: deleting) { row in
            Button("Move to Trash", role: .destructive) { Task { await file(row, core: core, trash: true) } }
            Button("Cancel", role: .cancel) {}
        } message: { Text($0.subject) }
        .safeAreaInset(edge: .bottom) {
            if let notice = store.notice {
                HStack {
                    Image(systemName: notice.refused ? "exclamationmark.triangle.fill" : "checkmark.circle.fill")
                        .foregroundStyle(notice.refused ? .orange : .green)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(notice.text).font(.subheadline)
                        if let subject = notice.subject {
                            Text(verbatim: subject).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                        }
                    }
                    Spacer()
                    if notice.undoable {
                        Button("Undo") { Task { await undoFiling(notice, core: core) } }
                            .disabled(store.filing)
                    }
                    Button("Dismiss", systemImage: "xmark") {
                        if store.notice?.id == notice.id { store.notice = nil }
                    }.labelStyle(.iconOnly)
                }
                .padding().background(.regularMaterial, in: RoundedRectangle(cornerRadius: 18))
                .padding(.horizontal).padding(.bottom, 4)
            }
        }
        .animation(reduceMotion ? nil : .easeOut(duration: 0.18), value: store.notice)
    }

    private func reader(_ core: Core, _ copy: MailCopy) -> some View {
        MobileReader(core: core, copy: copy, markedRead: mailbox.markedRead) { message, mode in composing = ComposeDestination(original: message, mode: mode) }
            .id(copy)
    }

    private func messageList(_ core: Core) -> some View {
        List {
            if !mailbox.rows.isEmpty {
                Section {
                    ForEach(mailbox.rows, id: \.copy) { row in
                        let copy = MailCopy(row)
                        Button {
                            searchFocused = false
                            if sizeClass == .regular { selected = copy }
                            else { path = [copy] }
                        } label: {
                            HStack(spacing: 8) {
                                MobileMailRow(row: row)
                                if sizeClass != .regular {
                                    Image(systemName: "chevron.forward").font(.caption.weight(.semibold))
                                        .foregroundStyle(.tertiary).accessibilityHidden(true)
                                }
                            }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityAddTraits(selected == copy && sizeClass == .regular ? .isSelected : [])
                        .listRowBackground(selected == copy && sizeClass == .regular ? Color.accentColor.opacity(0.10) : nil)
                            .swipeActions(edge: .leading, allowsFullSwipe: false) {
                                Button(row.seen ? "Mark unread" : "Mark read", systemImage: row.seen ? "envelope.badge" : "envelope.open") {
                                    Task { await flag(row, .seen, on: !row.seen, core: core) }
                                }.tint(.blue)
                                Button(row.flagged ? "Unstar" : "Star", systemImage: row.flagged ? "star.slash" : "star") {
                                    Task { await flag(row, .flagged, on: !row.flagged, core: core) }
                                }.tint(.orange)
                            }
                            .swipeActions(edge: .trailing, allowsFullSwipe: false) {
                                Button("Archive", systemImage: "archivebox") { Task { await file(row, core: core, trash: false) } }
                                    .tint(.indigo).disabled(store.filing)
                                Button("Move", systemImage: "folder") { moving = row }.tint(.teal)
                                Button("Trash", systemImage: "trash", role: .destructive) { deleting = row }
                                    .disabled(store.filing)
                            }
                    }
                    if mailbox.hasMore {
                        Button("Load More Messages") { Task { await mailbox.load(core, more: true) } }
                            .disabled(mailbox.loading)
                    }
                } header: {
                    if mailbox.query.isEmpty {
                        MobileMailboxHeading(account: mailbox.folder?.account, accounts: store.accounts.count, messages: mailbox.total)
                            .textCase(nil).listRowInsets(EdgeInsets(top: 0, leading: 16, bottom: 4, trailing: 16))
                    }
                }
            }
        }
        .listStyle(.plain)
        .overlay { emptyInbox }
        .navigationTitle(mailbox.folder?.title ?? "Inbox")
        .navigationSplitViewColumnWidth(min: 310, ideal: 380, max: 500)
        .searchable(text: $mailbox.query, prompt: "Search mail")
        .searchFocused($searchFocused)
        .task(id: mailbox.listing) {
            if !mailbox.query.isEmpty { try? await Task.sleep(for: .milliseconds(220)) }
            if !Task.isCancelled { await mailbox.load(core) }
        }
        .toolbar {
            ToolbarItem(placement: .topBarLeading) {
                Button("Mailboxes", systemImage: "tray.2") { choosingMailbox = true }
            }
            ToolbarItem(placement: .primaryAction) {
                Button("Compose", systemImage: "square.and.pencil") { compose() }
                    .disabled(store.accounts.isEmpty)
            }
        }
        .refreshable { core.woke(); await refresh(core) }
    }

    @ViewBuilder private var emptyInbox: some View {
        if mailbox.rows.isEmpty {
            if mailbox.loading { ProgressView() }
            else if !mailbox.query.isEmpty { ContentUnavailableView.search(text: mailbox.query) }
            else if store.accounts.isEmpty {
                ContentUnavailableView {
                    Label("Your inbox starts here", systemImage: "tray")
                } description: { Text("Connect a mail account to read and reply from MailMind.") } actions: {
                    Button("View Accounts") { tab = .accounts }.buttonStyle(.glassProminent)
                }
            } else {
                ContentUnavailableView("No messages here", systemImage: "tray", description: Text("Pull down to check for mail."))
            }
        }
    }

    private func refreshAccounts(_ core: Core) async {
        do { try await store.reloadAccounts(core) }
        catch { if !Task.isCancelled { mailbox.issue = mobileProblem(error) } }
    }

    private func refresh(_ core: Core) async {
        await refreshAccounts(core)
        await mailbox.load(core)
    }

    private func compose() { composing = ComposeDestination(original: nil) }

    private func flag(_ row: API.FolderRow, _ flag: API.FlagName, on: Bool, core: Core) async {
        do {
            _ = try await core.post(API.Post.Flag.self, .init(flag: flag, folder: row.folder, key: row.key,
                                                            mutationId: UUID().uuidString, on: on, uid: row.uid))
            await mailbox.load(core)
        } catch { mailbox.issue = mobileProblem(error) }
    }

    /// The row leaves the list, and the message the reader beside it, at the click, as the Mac's File does: the
    /// server's answer can take seconds. A refusal brings both back.
    private func file(_ row: API.FolderRow, core: Core, trash: Bool) async {
        guard !store.filing else { return }
        store.filing = true
        store.notice = nil
        defer { store.filing = false }
        let id = UUID()
        let copy = MailCopy(row)
        let wasOpen = selected == copy
        mailbox.leave([copy])
        if wasOpen { selected = nil }
        do {
            let body = API.MoveBody(folder: row.folder, key: row.key, mutationId: id.uuidString,
                                    uid: row.uid, undoGroup: id.uuidString)
            let done = trash ? try await core.post(API.Post.Trash.self, body) : try await core.post(API.Post.Archive.self, body)
            mailbox.settle([copy], took: true)
            let subject = row.subject.isEmpty ? String(localized: "No subject") : row.subject
            store.notice = .init(done.msg.localizedCapitalized, id: id, subject: subject, undoable: done.undoable)
        } catch {
            mailbox.settle([copy], took: false)
            // Back where it was, unless another message was opened meanwhile.
            if wasOpen, selected == nil { selected = copy }
            mailbox.issue = mobileProblem(error)
        }
        await mailbox.load(core)
    }

    private func undoFiling(_ notice: MobileMailStore.Notice, core: Core) async {
        guard notice.undoable, store.notice?.id == notice.id, !store.filing else { return }
        store.filing = true
        store.notice = nil
        defer { store.filing = false }
        do {
            _ = try await core.post(API.Post.Undo.self, .init(group: notice.id.uuidString))
            store.notice = .init("Move undone")
            await mailbox.load(core)
        } catch let problem as Problem where problem.more["empty"] == .bool(true) {
            mailbox.issue = "This move is no longer available to undo."
        } catch {
            // The core keeps failed reversals for another try under the same ID.
            if store.notice == nil { store.notice = notice }
            mailbox.issue = mobileProblem(error)
        }
    }
}

private struct MobileMailboxHeading: View {
    let account: String?
    let accounts: Int
    let messages: Int
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        HStack(spacing: 8) {
            VStack(alignment: .leading, spacing: 3) {
                if let account { Text(verbatim: account).font(.subheadline.weight(.semibold)) }
                else { Text("\(accounts) \(accounts == 1 ? "account" : "accounts")").font(.subheadline.weight(.semibold)) }
                Text("\(messages.formatted()) messages").font(.caption).foregroundStyle(.secondary)
            }
            Spacer(minLength: 4)
            MeadowScene(seed: 7)
                .meadowLight(scheme == .dark ? .night : .day)
                .frame(maxWidth: 135).frame(height: 46)
                .clipShape(RoundedRectangle(cornerRadius: 10))
                .accessibilityHidden(true)
        }
        .foregroundStyle(.primary)
        .padding(.vertical, 4)
    }
}

struct MobileAvatar: View {
    let name: String?
    let address: String?
    @ScaledMetric(relativeTo: .body) private var size = 38.0

    var body: some View {
        let hues: [Color] = [.indigo, .teal, .brown, .purple, .blue, .green]
        let hue = hues[Monogram.hue(address ?? name) % hues.count]
        Text(verbatim: Monogram.initials(name: name, address: address))
            .font(.system(.subheadline, design: .rounded, weight: .semibold))
            .foregroundStyle(hue).frame(width: size, height: size)
            .background(hue.opacity(0.12), in: Circle()).accessibilityHidden(true)
    }
}

private struct MobileMailRow: View {
    let row: API.FolderRow
    @Environment(\.dynamicTypeSize) private var type

    var body: some View {
        HStack(alignment: .top, spacing: 11) {
            if !type.isAccessibilitySize { MobileAvatar(name: row.fromName, address: row.fromAddr) }
            VStack(alignment: .leading, spacing: 4) {
                HStack(alignment: .firstTextBaseline) {
                    if !row.seen { Circle().fill(.tint).frame(width: 7, height: 7).accessibilityLabel("Unread") }
                    Text(row.sender).font(.headline).foregroundStyle(.primary).lineLimit(1)
                    Spacer(minLength: 4)
                    if row.flagged { Image(systemName: "flag.fill").foregroundStyle(.orange).accessibilityLabel("Flagged") }
                    if row.hasAttach { Image(systemName: "paperclip").accessibilityLabel("Attachment") }
                    Text(row.ts.map { RowDate.text(Int64($0)) } ?? row.when).lineLimit(1)
                        .layoutPriority(1)
                }
                .font(.caption).foregroundStyle(.secondary)
                Text(row.subject.isEmpty ? "No subject" : row.subject)
                    .font(.subheadline.weight(row.seen ? .regular : .semibold)).lineLimit(type.isAccessibilitySize ? nil : 2)
                if !row.snippet.isEmpty {
                    Text(row.snippet).font(.subheadline).foregroundStyle(.secondary).lineLimit(type.isAccessibilitySize ? 3 : 2)
                }
            }
        }
        .padding(.vertical, 6)
        .accessibilityElement(children: .combine)
    }
}
#endif
