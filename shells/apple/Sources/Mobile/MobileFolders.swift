#if os(iOS)
import SwiftUI

struct MobileFolder: Hashable {
    let account: String
    let name: String
    var title: String {
        switch AttentionStack(folder: name) {
        case .snoozed: "Snoozed"
        case .muted: "Muted"
        case .waiting: "Waiting"
        case .replyLater: "Reply Later"
        case nil: name.uppercased() == "INBOX" ? "Inbox" : name
        }
    }
}

struct MobileFolders: View {
    let core: Core
    let accounts: [API.AccountRow]
    let current: MobileFolder?
    let open: (MailCopy) -> Void
    let choose: (MobileFolder?) -> Void
    @State private var folders: [String: [API.RailFolder]] = [:]
    @State private var problems: [String: String] = [:]
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            List {
                Button { select(nil) } label: {
                    HStack {
                        Label("All Inboxes", systemImage: "tray.2")
                        Spacer()
                        if current == nil { Image(systemName: "checkmark") }
                    }
                }
                NavigationLink { MobileRules(core: core) } label: { Label("Rules and filters", systemImage: "line.3.horizontal.decrease") }
                NavigationLink { MobileDocuments(core: core, open: open) } label: { Label("Documents", systemImage: "doc.on.doc") }
                NavigationLink { MobileOutbox(core: core) } label: { Label("Outbox", systemImage: "tray.and.arrow.up") }
                ForEach(accounts.compactMap(\.email), id: \.self) { email in
                    Section(email) {
                        NavigationLink("Screen new senders") { MobileGate(core: core, account: email) }
                        ForEach(AttentionStack.allCases, id: \.self) { stack in
                            let choice = MobileFolder(account: email, name: stack.rawValue)
                            Button(choice.title) { select(choice) }
                        }
                        if let items = folders[email] {
                            ForEach(items, id: \.name) { folder in
                                let choice = MobileFolder(account: email, name: folder.name)
                                Button { select(choice) } label: {
                                    HStack {
                                        Label(choice.title, systemImage: icon(folder.role))
                                        Spacer()
                                        if choice == current { Image(systemName: "checkmark") }
                                        if folder.unseen > 0 { Text(folder.unseen, format: .number).foregroundStyle(.secondary) }
                                    }
                                }
                            }
                        } else if let problem = problems[email] {
                            Text(problem).foregroundStyle(.secondary)
                            Button("Try Again") { Task { await load(email) } }
                        } else { ProgressView().task { await load(email) } }
                    }
                }
            }
            .navigationTitle("Mailboxes")
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Close") { dismiss() } } }
        }
        .presentationDetents([.medium, .large])
    }

    private func load(_ email: String) async {
        do {
            folders[email] = try await core.get(API.Get.Folders.self, ["account": email]).folders
            problems[email] = nil
        } catch { problems[email] = mobileProblem(error) }
    }

    private func select(_ value: MobileFolder?) { choose(value); dismiss() }
    private func icon(_ role: String) -> String {
        switch role.lowercased() {
        case "inbox": "tray"
        case "drafts": "doc"
        case "sent": "paperplane"
        case "trash": "trash"
        case "archive": "archivebox"
        default: "folder"
        }
    }
}

private struct MobileGate: View {
    @State private var model: ScreenerModel
    init(core: Core, account: String) {
        _model = State(initialValue: ScreenerModel(account: account, link: CoreLink(core), notices: DeskNotices()))
    }
    var body: some View {
        List {
            Section {
                Button("Suggest decisions", systemImage: "sparkles") { Task { await model.suggest() } }
                    .disabled(model.suggesting || model.rows.isEmpty)
            } footer: { Text("Let In and Screen Out save a rule for future mail from that sender.") }
            if let notice = model.notices.shown { Text(notice.text) }
            if model.queue == nil { Button("Reload senders") { Task { await model.reload() } } }
            else if model.rows.isEmpty { Text("No senders waiting") }
            ForEach(model.rows, id: \.fromAddr) { row in
                VStack(alignment: .leading, spacing: 8) {
                    Text(row.fromAddr).font(.headline)
                    if case .suggests(let suggestion) = model.said(of: row.fromAddr) { Text(ScreenerModel.word(suggestion.verdict) + " · " + suggestion.why).font(.callout) }
                    HStack {
                        Button("Let In") { Task { await model.decide(row.fromAddr, .keep) } }
                        Button("Screen Out") { Task { await model.decide(row.fromAddr, .block) } }
                        Button("Later") { model.putOff(row.fromAddr) }
                    }.buttonStyle(.bordered)
                }
            }
        }.navigationTitle("At the gate").task { await model.load() }
    }
}

struct MobileMove: View {
    let core: Core
    let row: API.FolderRow
    let move: (String) async throws -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var folders: [API.RailFolder] = []
    @State private var problem: String?
    @State private var busy = false
    @State private var newName = ""

    var body: some View {
        NavigationStack {
            List {
                if let problem { Text(problem).foregroundStyle(.red) }
                Section(row.account) {
                    ForEach(folders.filter { $0.name != row.folder }, id: \.name) { folder in
                        Button(folder.name) { send(to: folder.name) }
                    }
                }
                Section("New folder") {
                    TextField("Folder name", text: $newName)
                    Button("Create and move") { send(to: newName, create: true) }
                        .disabled(newName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
            .disabled(busy)
            .navigationTitle("Move message")
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.disabled(busy) } }
            .task {
                do { folders = try await core.get(API.Get.Folders.self, ["account": row.account]).folders }
                catch { problem = mobileProblem(error) }
            }
        }
    }

    private func send(to name: String, create: Bool = false) {
        guard !busy else { return }
        busy = true
        Task {
            defer { busy = false }
            do {
                var target = name
                if create {
                    let made = try await core.post(API.Post.FoldersCreate.self, API.NewFolderBody(account: row.account, name: name))
                    target = made.folder
                    folders = try await core.get(API.Get.Folders.self, ["account": row.account]).folders
                    newName = ""
                }
                try await move(target)
                dismiss()
            } catch { problem = mobileProblem(error) }
        }
    }
}

private struct MobileRules: View {
    let core: Core
    @Environment(\.openURL) private var openURL
    @State private var group: String?
    @State private var model: CurateModel
    @State private var token = ""
    @State private var rule = API.RuleChange.keep
    @State private var editing = false
    @State private var filter = CurateModel.FilterForm.new()
    @State private var problem: String?
    @State private var saving = false

    init(core: Core) {
        self.core = core
        _model = State(initialValue: CurateModel(link: CoreLink(core), notices: DeskNotices()))
    }

    var body: some View {
        List {
            if let notice = model.notices.shown {
                Text(notice.text)
                if notice.undoable, let group {
                    Button("Undo " + (notice.undo ?? "change")) {
                        Task {
                            do {
                                _ = try await core.post(API.Post.Undo.self, .init(group: group))
                                model.notices.say("Change undone")
                                await model.load()
                            } catch { model.notices.say(mobileProblem(error), refused: true) }
                        }
                    }
                }
            }
            Section {
                NavigationLink("Review inbox cleanup") { cleanup }
            }
            Section("Sender rules") {
                TextField("Email address or domain", text: $token)
                    .keyboardType(.emailAddress).textInputAutocapitalization(.never).autocorrectionDisabled()
                Picker("Action", selection: $rule) {
                    Text("Keep").tag(API.RuleChange.keep)
                    Text("Block").tag(API.RuleChange.block)
                }
                Button("Save sender rule") {
                    Task {
                        saving = true
                        defer { saving = false }
                        if await model.rule(token, rule) { token = "" }
                    }
                }.disabled(saving || token.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
            if let rules = model.rules {
                rulesSection("Always keep", rules.keepSenders + rules.keepDomains)
                rulesSection("Always block", rules.blockSenders + rules.blockDomains)
                Section {
                    ForEach(model.shelfLives, id: \.token) { life in
                        Button {
                            model.shelfForm = .changing(life.token, hours: life.hours)
                        } label: {
                            LabeledContent(life.token, value: CurateModel.lifeWords(life.hours))
                        }
                        .accessibilityHint("Change the shelf life for \(life.token)")
                        .swipeActions(allowsFullSwipe: false) {
                            Button("Clear", role: .destructive) { Task { await model.clearShelfLife(life.token) } }
                        }
                    }
                    Button("New shelf life") { model.shelfForm = .new() }
                } header: { Text("Shelf life") } footer: {
                    Text("Mail from these senders leaves your Inbox for Trash once it has been there this long.")
                }
                Section("Mail filters") {
                    ForEach(rules.filters, id: \.id) { item in
                        Button {
                            filter = .init(id: item.id, query: item.q, star: item.star, read: item.read)
                            problem = nil
                            editing = true
                        } label: {
                            VStack(alignment: .leading) {
                                Text(item.q)
                                Text(CurateModel.does(item)).font(.footnote).foregroundStyle(.secondary)
                            }
                        }.swipeActions(allowsFullSwipe: false) {
                            Button("Remove", role: .destructive) { Task { await model.removeFilter(item) } }
                        }
                    }
                    Button("Add filter") { filter = .new(); problem = nil; editing = true }
                }
            }
        }
        .navigationTitle("Rules and filters").task {
            model.openPage = { url in openURL(url) }
            model.nextUndoGroup = {
                let id = newUndoGroup()
                group = id
                return id
            }
            await model.load()
        }
        .sheet(item: $model.shelfForm) { form in
            MobileShelfLife(ask: ShelfLifeAsk(form, model: model))
        }
        .sheet(isPresented: $editing) {
            NavigationStack {
                Form {
                    TextField("Search query", text: $filter.query)
                    Toggle("Star matching mail", isOn: $filter.star)
                    Toggle("Mark as read", isOn: $filter.read)
                    if let problem { Text(problem) }
                }
                .navigationTitle("Mail filter")
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) { Button("Cancel") { editing = false } }
                    ToolbarItem(placement: .confirmationAction) {
                        Button("Save") {
                            Task {
                                saving = true
                                defer { saving = false }
                                do { try await model.save(filter); editing = false }
                                catch { problem = mobileProblem(error) }
                            }
                        }.disabled(saving || filter.query.isEmpty || !(filter.star || filter.read))
                    }
                }
            }
        }
    }

    private var cleanup: some View {
        List {
            if let notice = model.notices.shown { Text(notice.text) }
            if let asked = model.cleaning {
                Section(asked.preview.fromAddr) {
                    Text("Block this sender and sweep \(asked.preview.sweepCount) messages.")
                    if asked.method != "none" {
                        // A closure, as the Mac's sheet has it: the method itself handed to `set:` crashes
                        // Swift 6.3.3's compiler in a Release build (#91).
                        Toggle("Also unsubscribe",
                               isOn: Binding(get: { asked.unsubscribe }, set: { model.chooseUnsubscribe($0) }))
                    }
                    if asked.sendsUnsubscribe { Text("Unsubscribing can’t be undone.").font(.footnote) }
                    Button(asked.armed ? "Confirm cleanup" : "Clean up sender", role: .destructive) {
                        Task { await model.pressCleanup() }
                    }
                    Button("Cancel") { model.cleaning = nil }
                }
            } else {
                Section("Frequent senders") {
                    ForEach(model.flood?.senders ?? [], id: \.fromAddr) { sender in
                        Button { Task { await model.previewCleanup(sender.fromAddr) } } label: {
                            LabeledContent(sender.fromAddr, value: String(sender.count))
                        }
                    }
                    if model.flood?.senders.isEmpty == true { Text("No senders to review") }
                }
            }
            Section("Inbox sweep") {
                if let busy = model.sweepBusy { ProgressView(busy.words) }
                else if let preview = model.sweepArmed {
                    Text("Move \(preview.planned) messages from \(preview.account) to Trash?")
                    ForEach(preview.going ?? [], id: \.bucket) { bucket in
                        LabeledContent(bucket.bucket, value: String(bucket.count))
                        Text(CurateModel.sweepSenders(bucket)).font(.footnote)
                    }
                    ForEach(CurateModel.sweepNotes(preview), id: \.self) { Text($0).font(.footnote) }
                    Button("Confirm sweep", role: .destructive) { Task { await model.sweep() } }
                    Button("Cancel") { model.abortSweep() }
                } else {
                    ForEach(model.stats?.accounts ?? [], id: \.account) { account in
                        Button { Task { await model.armSweep(account.account) } } label: {
                            LabeledContent(account.alias ?? account.account, value: "Preview sweep")
                        }
                    }
                }
            }
            Section("Recent activity") {
                ForEach(Array(model.audit.enumerated()), id: \.offset) { _, event in
                    VStack(alignment: .leading) {
                        Text(event.subject ?? event.token ?? event.kind)
                        Text(event.ts + " · " + event.kind).font(.caption).foregroundStyle(.secondary)
                    }
                }
            }
        }.navigationTitle("Inbox cleanup")
    }

    @ViewBuilder private func rulesSection(_ name: String, _ tokens: [String]) -> some View {
        if !tokens.isEmpty {
            Section(name) {
                ForEach(tokens, id: \.self) { value in
                    Text(value).swipeActions(allowsFullSwipe: false) {
                        Button("Remove", role: .destructive) { Task { await model.rule(value, .remove) } }
                    }
                }
            }
        }
    }
}

/// A sender's or a domain's shelf life, as the Mac's sheet asks it: how long its mail stays in the Inbox before it
/// goes to Trash, with what the next round would take shown before anything is kept.
private struct MobileShelfLife: View {
    @State var ask: ShelfLifeAsk
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("name@host or domain.com", text: $ask.form.token)
                        .keyboardType(.emailAddress).textInputAutocapitalization(.never).autocorrectionDisabled()
                        .disabled(ask.form.held || ask.busy)
                        .accessibilityLabel("Mail from this sender or domain")
                } header: { Text("Mail from this sender or domain") }
                Section {
                    TextField("7", text: $ask.form.amount)
                        .keyboardType(.decimalPad)
                        .accessibilityLabel("How long")
                    Picker("Hours or days", selection: $ask.form.unit) {
                        ForEach(CurateModel.ShelfForm.Unit.allCases) { Text($0.title).tag($0) }
                    }
                    .pickerStyle(.segmented)
                } header: { Text("leaves your Inbox for Trash once it has been there") } footer: {
                    Text("It goes whether or not you have read it or starred it. MailMind checks about once an hour. Undo doesn’t bring it back: it stays in Trash until your mail server empties that.")
                }
                .disabled(ask.busy)
                if ask.busy, ask.shown == nil {
                    Section { ProgressView("Looking at your Inbox…") }
                }
                if let shown = ask.shown {
                    Section {
                        Text(CurateModel.goingWords(shown.count))
                        ForEach(Array(shown.examples.enumerated()), id: \.offset) { _, message in
                            LabeledContent(message.subject.isEmpty ? String(localized: "(no subject)") : message.subject,
                                           value: ShelfLifeAsk.when(message.arrived))
                                .font(.footnote)
                        }
                        if let more = CurateModel.moreWords(shown) { Text(more).font(.footnote).foregroundStyle(.secondary) }
                        if let unread = CurateModel.unreadWords(shown, { $0 }) { Text(unread).font(.footnote).foregroundStyle(.red) }
                    }
                }
                if !ask.why.isEmpty {
                    Section { Text(ask.why).foregroundStyle(.red) }
                }
            }
            .navigationTitle(ask.form.held ? "Change shelf life" : "New shelf life")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") {
                        ask.model.shelfForm = nil
                        dismiss()
                    }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button(ask.pressWords) { Task { if await ask.press() { dismiss() } } }
                        .disabled(ask.busy)
                }
            }
        }
    }
}

private struct MobileDocuments: View {
    @State private var model: DocumentsModel
    let open: (MailCopy) -> Void

    init(core: Core, open: @escaping (MailCopy) -> Void) {
        _model = State(initialValue: DocumentsModel(wire: Wire(core)))
        self.open = open
    }

    var body: some View {
        List {
            Picker("Show", selection: $model.kind) {
                Text("All files").tag(API.DocumentKind?.none)
                ForEach(API.DocumentKind.allCases, id: \.self) { kind in
                    Text(DocumentsModel.label(kind)).tag(Optional(kind))
                }
            }
            Picker("Group", selection: $model.showing) {
                ForEach(DocumentsModel.Showing.allCases) { Text($0.title).tag($0) }
            }
            if model.failed {
                Button("Couldn’t load files. Try again") { model.reload() }
            } else if model.first == nil {
                ProgressView("Reading attachments")
            } else if model.docs.isEmpty {
                ContentUnavailableView("No matching documents", systemImage: "doc")
            }
            ForEach(Array(model.docs.enumerated()), id: \.element) { index, doc in
                if model.showing != .newest && (index == 0 || model.docs[index - 1].group != doc.group) {
                    Text(model.heading(of: doc)).font(.headline).accessibilityAddTraits(.isHeader)
                }
                Button {
                    open(.named(key: doc.key, folder: doc.folder, uid: doc.uid, account: doc.account))
                } label: {
                    VStack(alignment: .leading, spacing: 4) {
                        Text(doc.filename).font(.body)
                        Text(doc.subject).font(.subheadline).foregroundStyle(.secondary)
                    }
                }
            }
            if model.left > 0 {
                Button("Load more files") { model.more() }.disabled(model.readingMore)
            }
        }
        .navigationTitle("Documents")
        .searchable(text: $model.typed, prompt: "Filename, sender or subject")
        .task { model.reload() }
    }
}

private struct MobileOutbox: View {
    @State private var tray: OutboxTray
    @State private var notices: DeskNotices
    init(core: Core) {
        let notices = DeskNotices()
        _notices = State(initialValue: notices)
        _tray = State(initialValue: OutboxTray(routes: core, say: { notices.say($0) }))
    }

    var body: some View {
        List {
            if let notice = notices.shown { Text(notice.text) }
            ForEach(tray.items) { item in
                VStack(alignment: .leading, spacing: 6) {
                    Text(item.subject.isEmpty ? "(no subject)" : item.subject).font(.headline)
                    Text(OutboxTray.label(item).capitalized).font(.subheadline)
                    Text(OutboxTray.detail(item)).font(.footnote).foregroundStyle(.secondary)
                    HStack {
                        if item.scheduled || item.retrying {
                            Button(item.retrying ? "Try Now" : "Send Now") { Task { await tray.sendNow(item.id) } }
                            Button("Cancel send") { Task { await tray.cancel(item.id) } }
                        }
                        if item.state == "error" {
                            Button(item.unsure ? "Send Again" : "Retry") { Task { await tray.retry(item.id) } }
                        }
                    }.buttonStyle(.bordered)
                }
            }
            ForEach(tray.held) { change in
                VStack(alignment: .leading) {
                    Text(OutboxTray.whatItDoes(change)).font(.headline)
                    Text(change.subject ?? change.account)
                    if change.state == "error" {
                        Button("Retry") { Task { await tray.act("retry", change.id) } }
                    }
                }
            }
            ForEach(tray.drafts) { draft in
                LabeledContent(draft.subject.isEmpty ? "(no subject)" : draft.subject,
                               value: draft.kept ? OutboxTray.kept : "Draft waiting")
            }
            if tray.items.isEmpty && tray.held.isEmpty && tray.drafts.isEmpty {
                ContentUnavailableView("Nothing queued", systemImage: "tray",
                    description: Text("Scheduled messages and changes waiting to sync appear here."))
            }
        }.navigationTitle("Outbox").task { await tray.load() }.refreshable { await tray.load() }
    }
}
#endif
