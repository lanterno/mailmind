#if os(iOS)
import SwiftUI

/// The process's core, which every window shares, with the accounts it reads mail from.
@MainActor @Observable
final class MobileMailStore {
    static let shared = MobileMailStore()

    private(set) var core: Core?
    private(set) var accounts: [API.AccountRow] = []
    private(set) var launchIssue: String?
    private var opening = false
    private var accountRead = 0
    /// The windows' mailboxes, each told of every event.
    @ObservationIgnored private let mailboxes = NSHashTable<MobileMailbox>.weakObjects()

    /// Tell `mailbox` of each event from now on, while its window has it.
    func tell(_ mailbox: MobileMailbox) { mailboxes.add(mailbox) }

    func start() async {
        guard core == nil, !opening else { return }
        opening = true
        defer { opening = false }
        launchIssue = nil
        do {
            let opened = try await Core.open(.ofThisProcess())
            core = opened
            Task { await listen(opened) }
        } catch HostProblem.NotOpened(let why, _) where why.localizedCaseInsensitiveContains("keychain") {
            launchIssue = """
                MailMind couldn’t open its encrypted mailbox with the device Keychain. Unlock your device and try again.
                """
        } catch { launchIssue = MailApp.words(error) }
    }

    func reloadAccounts(_ core: Core) async throws {
        accountRead += 1
        let request = accountRead
        let updated = try await core.get(API.Get.Accounts.self).accounts
        if request == accountRead { accounts = updated }
    }

    /// One subscription serves every window for the lifetime of the core, taken again where it ends.
    private func listen(_ core: Core) async {
        while !Task.isCancelled {
            do {
                for await event in try await core.events() {
                    for mailbox in mailboxes.allObjects { mailbox.heard(event) }
                }
            } catch {
                // The core may temporarily have all of its event listeners in use.
            }
            do { try await AppSeams.clock.sleep(for: .seconds(3), ticking: true) } catch { return }
        }
    }
}

private enum MobileTab: Hashable { case inbox, brief, accounts }

struct MobileMail: View {
    private let store = MobileMailStore.shared
    @State private var mailbox = MobileMailbox()
    @State private var tab = MobileTab.inbox
    @FocusState private var searchFocused: Bool
    @Environment(\.horizontalSizeClass) private var sizeClass
    private struct ComposeDestination: Identifiable {
        let id = UUID()
        let original: API.MessageOpened?
        var mode: API.ComposeMode = .reply
    }
    @State private var composing: ComposeDestination?
    @State private var choosingMailbox = false
    @State private var moving: MessageRow?
    @State private var deleting: MessageRow?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.scenePhase) private var phase

    var body: some View {
        Group {
            if let core = store.core {
                TabView(selection: $tab) {
                    Tab("Inbox", systemImage: "tray", value: MobileTab.inbox) { inbox(core) }
                    Tab("Brief", systemImage: "sun.horizon", value: MobileTab.brief) {
                        MobileBrief(core: core) { source in
                            mailbox.selection.copy = source
                            tab = .inbox
                        }
                    }
                    Tab("Accounts", systemImage: "person.crop.circle", value: MobileTab.accounts) {
                        MobileAccounts(core: core) { await refresh(core) }
                    }
                }
                .sheet(item: $composing) { destination in
                    MobileCompose(core: core, accounts: store.accounts, reply: destination.original,
                                  mode: destination.mode) { mailbox.notice = MobileNotice("Message queued") }
                }
                .task {
                    store.tell(mailbox)
                    await refreshAccounts(core)
                }
                .onChange(of: store.accounts.compactMap(\.email)) { _, addresses in mailbox.keep(to: addresses) }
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
                NavigationStack(path: $mailbox.path) {
                    messageList(core)
                        .navigationDestination(for: MailCopy.self) { copy in reader(core, copy) }
                }
            } else {
                NavigationSplitView {
                    messageList(core)
                } detail: {
                    // A stack of its own for each message: what was opened from one (its formatted view) goes with
                    // it when another is chosen, and has a back button to the message it came from.
                    if let open = mailbox.selection.copy { NavigationStack { reader(core, open) }.id(open) }
                    else {
                        ContentUnavailableView("Select a message", systemImage: "envelope.open",
                                               description: Text("Choose an email from your inbox to read it here."))
                    }
                }
                .navigationSplitViewStyle(.balanced)
            }
        }
        .sheet(isPresented: $choosingMailbox) {
            MobileFolders(core: core, accounts: store.accounts, current: mailbox.place, open: { source in
                choosingMailbox = false
                mailbox.selection.copy = source
            }) { mailbox.go(to: $0) }
        }
        .sheet(isPresented: Binding(get: { moving != nil }, set: { if !$0 { moving = nil } })) {
            if let row = moving {
                MobileMove(core: core, row: row) { folder in try await mailbox.move(row, to: folder) }
            }
        }
        .confirmationDialog("Move this message to Trash?",
                            isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }),
                            titleVisibility: .visible, presenting: deleting) { row in
            Button("Move to Trash", role: .destructive) { Task { await mailbox.file(.trash, row) } }
            Button("Cancel", role: .cancel) {}
        } message: { Text($0.subject) }
        .safeAreaInset(edge: .bottom) {
            if let notice = mailbox.notice {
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
                    if notice.undo != nil {
                        Button("Undo") { Task { await mailbox.undo(notice) } }
                    }
                    Button("Dismiss", systemImage: "xmark") {
                        if mailbox.notice == notice { mailbox.notice = nil }
                    }.labelStyle(.iconOnly)
                }
                .padding().background(.regularMaterial, in: RoundedRectangle(cornerRadius: 18))
                .padding(.horizontal).padding(.bottom, 4)
            }
        }
        .animation(reduceMotion ? nil : .easeOut(duration: 0.18), value: mailbox.notice)
    }

    private func reader(_ core: Core, _ copy: MailCopy) -> some View {
        MobileReader(core: core, copy: copy, read: { await mailbox.markOpenedRead(copy) }) { message, mode in
            composing = ComposeDestination(original: message, mode: mode)
        }
        .id(copy)
    }

    private func messageList(_ core: Core) -> some View {
        let mine = SendGuard.mineSet(store.accounts.compactMap(\.email))
        return List {
            if let list = mailbox.list, list.watchedTotal > 0 {
                Section {
                    if let problem = list.problem { MobileListProblem(problem: problem, list: list) }
                    // A row's number in the list is all that names it: one the window doesn't hold has nothing else
                    // yet.
                    ForEach(0..<list.watchedTotal, id: \.self) { position in
                        MobileMailLine(mailbox: mailbox, list: list, position: position, mine: mine,
                                       beside: sizeClass == .regular, chosen: { searchFocused = false },
                                       move: { moving = $0 }, delete: { deleting = $0 })
                    }
                } header: {
                    if mailbox.query.isEmpty {
                        MobileMailboxHeading(account: mailbox.place.account, accounts: store.accounts.count,
                                             messages: list.watchedTotal)
                            .textCase(nil).listRowInsets(EdgeInsets(top: 0, leading: 16, bottom: 4, trailing: 16))
                    }
                }
            }
        }
        // Another list begins at its top.
        .id(mailbox.list?.list)
        .listStyle(.plain)
        .overlay { emptyList }
        .navigationTitle(mailbox.place.title())
        .navigationSplitViewColumnWidth(min: 310, ideal: 380, max: 500)
        .searchable(text: $mailbox.query, prompt: "Search mail")
        .searchFocused($searchFocused)
        .task(id: mailbox.wanted) {
            if !mailbox.query.isEmpty { try? await AppSeams.clock.sleep(for: .milliseconds(220)) }
            if !Task.isCancelled { mailbox.show(core) }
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

    /// What stands where the rows would, with none to show.
    @ViewBuilder private var emptyList: some View {
        if let list = mailbox.list, list.watchedTotal == 0 {
            if mailbox.isBehind {
                ProgressView()
            } else if let problem = list.problem {
                ContentUnavailableView {
                    Label("Couldn’t load messages", systemImage: "tray")
                } description: { Text(problem) } actions: { MobileRetry(list: list) }
            } else if list.firstRowsAt == nil {
                ProgressView()
            } else if case .search(let words, _, _, _) = list.list {
                ContentUnavailableView.search(text: words)
            } else if store.accounts.isEmpty {
                ContentUnavailableView {
                    Label("Your inbox starts here", systemImage: "tray")
                } description: { Text("Connect a mail account to read and reply from MailMind.") } actions: {
                    Button("View Accounts") { tab = .accounts }.buttonStyle(.glassProminent)
                }
            } else if list.facts.sync == .syncing {
                ProgressView("Reading this folder for the first time")
            } else if list.facts.sync == .failed {
                ContentUnavailableView {
                    Label("Couldn’t sync this folder", systemImage: "tray")
                } actions: { MobileRetry(list: list) }
            } else {
                ContentUnavailableView("No messages here", systemImage: "tray",
                                       description: Text("Pull down to check for mail."))
            }
        }
    }

    private func refreshAccounts(_ core: Core) async {
        do { try await store.reloadAccounts(core) }
        catch { if !Task.isCancelled { mailbox.issue = said(error) } }
    }

    /// Read the accounts and the list on screen again, its folder with it, until both have been.
    private func refresh(_ core: Core) async {
        await refreshAccounts(core)
        await mailbox.list?.reread()
    }

    private func compose() { composing = ComposeDestination(original: nil) }
}

/// One line of the list: the message there, or its shape until the core has sent it. It reads its own row, so a batch
/// draws the lines on screen again and never the list around them.
private struct MobileMailLine: View {
    let mailbox: MobileMailbox
    let list: MailListModel
    let position: Int
    /// Your addresses: your own mail is named by whom it went to.
    let mine: Set<String>
    /// The message open stands beside the list, as on an iPad.
    let beside: Bool
    let chosen: () -> Void
    let move: (MessageRow) -> Void
    let delete: (MessageRow) -> Void

    var body: some View {
        let row = list.watchedRow(at: position), copy = row.map(MailCopy.init)
        let open = beside && copy != nil && copy == mailbox.selection.copy
        Button {
            chosen()
            mailbox.selection.copy = copy
        } label: {
            HStack(spacing: 8) {
                MobileMailRow(row: row, named: row.map { RowWords.who($0, mine: mine) },
                              when: row.map { mailbox.when($0) } ?? "", saysWhy: mailbox.saysWhy)
                if !beside {
                    Image(systemName: "chevron.forward").font(.caption.weight(.semibold))
                        .foregroundStyle(.tertiary).accessibilityHidden(true)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(row == nil)
        .accessibilityHidden(row == nil)
        .accessibilityAddTraits(open ? .isSelected : [])
        .listRowBackground(open ? Color.accentColor.opacity(0.10) : nil)
        .swipeActions(edge: .leading, allowsFullSwipe: false) {
            if let row {
                Button(row.unread ? "Mark read" : "Mark unread",
                       systemImage: row.unread ? "envelope.open" : "envelope.badge") {
                    Task { await mailbox.flag(row, .seen, on: row.unread) }
                }.tint(.blue)
                Button(row.flagged ? "Unstar" : "Star", systemImage: row.flagged ? "star.slash" : "star") {
                    Task { await mailbox.flag(row, .flagged, on: !row.flagged) }
                }.tint(.orange)
            }
        }
        .swipeActions(edge: .trailing, allowsFullSwipe: false) {
            if let row {
                Button("Archive", systemImage: "archivebox") { Task { await mailbox.file(.archive, row) } }.tint(.indigo)
                Button("Move", systemImage: "folder") { move(row) }.tint(.teal)
                Button("Trash", systemImage: "trash", role: .destructive) { delete(row) }
            }
        }
        .onAppear { list.appeared(position) }
    }
}

/// Try Again, under a list that couldn't be read: it turns in place until the list has been read again.
private struct MobileRetry: View {
    let list: MailListModel
    @State private var trying = false

    var body: some View {
        if trying {
            ProgressView()
        } else {
            Button("Try Again") {
                trying = true
                Task {
                    await list.reread()
                    trying = false
                }
            }
        }
    }
}

/// Said over a list whose rows are shown as they last came, where it couldn't be read since.
private struct MobileListProblem: View {
    let problem: String
    let list: MailListModel

    var body: some View {
        HStack {
            Text(problem).font(.footnote).foregroundStyle(.secondary)
            Spacer()
            MobileRetry(list: list).font(.footnote)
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

/// A message as a line of the list shows it, or with none come yet its shape, in the height most lines take.
private struct MobileMailRow: View {
    let row: MessageRow?
    /// Whom it names: who sent it, or whom your own went to.
    let named: RowWords.Who?
    let when: String
    /// `when` says why the message is in the list, on a line of its own.
    let saysWhy: Bool
    @Environment(\.dynamicTypeSize) private var type

    var body: some View {
        HStack(alignment: .top, spacing: 11) {
            if !type.isAccessibilitySize { MobileAvatar(name: named?.avatarName, address: named?.avatarAddress) }
            VStack(alignment: .leading, spacing: 4) {
                HStack(alignment: .firstTextBaseline) {
                    if row?.unread == true {
                        Circle().fill(.tint).frame(width: 7, height: 7).accessibilityLabel("Unread")
                    }
                    Text(named?.name ?? "Sender’s name").font(.headline).foregroundStyle(.primary).lineLimit(1)
                    Spacer(minLength: 4)
                    if row?.flagged == true {
                        Image(systemName: "flag.fill").foregroundStyle(.orange).accessibilityLabel("Flagged")
                    }
                    if row?.attachment == true { Image(systemName: "paperclip").accessibilityLabel("Attachment") }
                    if !saysWhy { Text(when).lineLimit(1).layoutPriority(1) }
                }
                .font(.caption).foregroundStyle(.secondary)
                if saysWhy {
                    Text(row == nil ? "Why it is here" : when)
                        .font(.caption).foregroundStyle(.secondary).lineLimit(type.isAccessibilitySize ? nil : 1)
                }
                Text(subject).font(.subheadline.weight(row?.unread == true ? .semibold : .regular))
                    .lineLimit(type.isAccessibilitySize ? nil : 2)
                if !snippet.isEmpty {
                    Text(snippet).font(.subheadline).foregroundStyle(.secondary)
                        .lineLimit(type.isAccessibilitySize ? 3 : 2)
                }
            }
        }
        .redacted(reason: row == nil ? .placeholder : [])
        .padding(.vertical, 6)
        .accessibilityElement(children: .combine)
    }

    private var subject: String {
        guard let row else { return "What the message is about" }
        return row.subject.isEmpty ? "No subject" : row.subject
    }
    private var snippet: String { row?.snippet ?? "The first words of the message, which run over to a second line" }
}
#endif
