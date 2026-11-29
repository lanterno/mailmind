#if os(iOS)
import SwiftUI

struct MobileAccounts: View {
    let core: Core
    let changed: () async -> Void
    @State private var accounts: [API.AccountRow] = []
    @State private var loading = true
    @State private var problem: String?
    @State private var editing: AccountEditor?

    private struct AccountEditor: Identifiable {
        var row: API.AccountRow?
        var id: String { row?.email ?? "new" }
    }

    var body: some View {
        NavigationStack {
            Group {
                if loading {
                    ProgressView("Loading accounts")
                } else if accounts.isEmpty, problem == nil {
                    ContentUnavailableView {
                        Label("Connect your mailbox", systemImage: "envelope")
                    } description: {
                        Text("Connect your email address to read and send mail on this device.")
                    } actions: {
                        Button("Add Account") { editing = AccountEditor() }
                            .buttonStyle(.borderedProminent)
                    }
                } else {
                    List {
                        if let problem {
                            Section {
                                Text(problem)
                                Button("Try Again") { Task { await load() } }
                            }
                        }
                        ForEach(accounts, id: \.email) { row in
                            Button { editing = AccountEditor(row: row) } label: {
                                HStack(spacing: 14) {
                                    Image(systemName: row.disabled ? "envelope.badge.slash" : "envelope")
                                        .foregroundStyle(.tint)
                                    VStack(alignment: .leading, spacing: 4) {
                                        Text(row.alias.flatMap { $0.isEmpty ? nil : $0 } ?? row.email ?? "Account")
                                            .font(.headline)
                                        if let email = row.email, let alias = row.alias, !alias.isEmpty {
                                            Text(email).font(.subheadline).foregroundStyle(.secondary)
                                        }
                                        if row.disabled { Text("Disabled").font(.caption).foregroundStyle(.secondary) }
                                    }
                                    Spacer()
                                    Image(systemName: "chevron.right").font(.caption.weight(.semibold))
                                        .foregroundStyle(.tertiary)
                                }
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .refreshable { await load() }
                }
            }
            .navigationTitle("Accounts")
            .toolbar {
                if !accounts.isEmpty {
                    ToolbarItem(placement: .primaryAction) {
                        Button("Add Account", systemImage: "plus") { editing = AccountEditor() }.labelStyle(.iconOnly)
                    }
                }
            }
            .sheet(item: $editing) { item in
                MobileAccountForm(core: core, row: item.row, known: accounts.compactMap(\.email)) {
                    editing = nil
                    await load()
                    await changed()
                }
            }
        }
        .task { await load() }
    }

    private func load() async {
        defer { loading = false }
        do {
            accounts = try await core.get(API.Get.Accounts.self).accounts
            problem = nil
        } catch {
            problem = (error as? Problem)?.description ?? "Couldn’t load the accounts."
        }
    }
}

private struct MobileAccountForm: View {
    let core: Core
    let row: API.AccountRow?
    let known: [String]
    let changed: () async -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var draft: AccountDraft
    @State private var automatic = true
    @State private var working = false
    @State private var result: String?
    @State private var error: String?
    @State private var removing = false

    init(core: Core, row: API.AccountRow?, known: [String], changed: @escaping () async -> Void) {
        self.core = core
        self.row = row
        self.known = known
        self.changed = changed
        _draft = State(initialValue: AccountDraft(editing: row))
    }

    private var valid: Bool {
        guard draft.alreadySetUp(among: known) == nil, draft.problem == nil, draft.type != .proton, Addresses.looksLikeAddress(draft.address) else { return false }
        return draft.type != .imap || (UInt16(draft.port).map { $0 > 0 } == true && UInt16(draft.smtpPort).map { $0 > 0 } == true)
    }

    var body: some View {
        NavigationStack {
            Form {
                Section("Mailbox") {
                    TextField("Email address", text: $draft.email)
                        .keyboardType(.emailAddress).textContentType(.username)
                        .textInputAutocapitalization(.never).autocorrectionDisabled().disabled(row != nil)
                    if row == nil {
                        Picker("Provider", selection: Binding(get: { automatic ? "auto" : draft.type.rawValue }, set: { value in
                            automatic = value == "auto"
                            draft.found = nil
                            draft.pick(AccountDraft.Kind(rawValue: value) ?? .imap)
                        })) {
                            Text("Detect from address").tag("auto")
                            ForEach(AccountDraft.Kind.allCases) { Text($0.label).tag($0.rawValue) }
                        }
                    } else { LabeledContent("Provider", value: draft.type.label) }
                    if let duplicate = draft.alreadySetUp(among: known) { Text(duplicate).font(.footnote) }
                    if let words = draft.presetWords {
                        switch words {
                        case .fits(let text): Text(text).font(.footnote)
                        case .offer(let text, let button): Text(text); Button(button) { draft.useFound() }
                        }
                    }
                    if draft.type == .proton {
                        Text("Proton Bridge runs on a desktop computer. Connect this mailbox in MailMind on your Mac.")
                    } else {
                        if let note = draft.note { Text(note).font(.footnote) }
                        if draft.typesPassword && !draft.unsupported {
                            SecureField(draft.type == .gentlemail ? "GentleMail API key" : draft.passwordPrompt, text: $draft.password)
                                .textContentType(.password).privacySensitive().accessibilityLabel(draft.type == .gentlemail ? "API key" : "Password")
                        }
                        if let link = draft.link, let url = URL(string: link.url) { Link("Provider setup instructions", destination: url) }
                    }
                }
                if draft.type == .imap && !draft.unsupported {
                    server("Incoming mail", host: $draft.host, port: $draft.port, tls: $draft.security,
                           prompt: "IMAP hostname", tlsPort: "993", startPort: "143")
                    server("Outgoing mail", host: $draft.smtpHost, port: $draft.smtpPort, tls: $draft.smtpSecurity,
                           prompt: "SMTP hostname (defaults to IMAP)", tlsPort: "465", startPort: "587")
                } else if draft.type == .gentlemail {
                    Section("GentleMail server") {
                        TextField("Hostname", text: $draft.host).textInputAutocapitalization(.never).autocorrectionDisabled().disabled(row != nil)
                    }
                }
                Section("Identity") {
                    TextField("Account name (optional)", text: $draft.alias)
                    TextField("Signature", text: $draft.signature, axis: .vertical)
                }
                Section {
                    Button(row != nil && draft.password.isEmpty ? "Test Saved Connection" : "Test Connection") {
                        Task { await test() }
                    }
                    .disabled(!valid)
                    if let result { Label(result, systemImage: "checkmark.circle").foregroundStyle(.secondary) }
                    if let error { Label(error, systemImage: "exclamationmark.circle").foregroundStyle(.red) }
                }
                if row != nil {
                    Section {
                        Button("Remove Account", role: .destructive) { removing = true }
                    }
                }
            }
            .onChange(of: automatic ? draft.presetQuery : nil) { draft.found = nil }
            .task(id: automatic ? draft.presetQuery : nil) {
                guard automatic, let address = draft.presetQuery else { return }
                do {
                    try await Task.sleep(for: .milliseconds(400))
                    let found = try await core.get(API.Get.AccountsPreset.self, ["email": address])
                    guard !Task.isCancelled, automatic, draft.presetQuery == address else { return }
                    draft.take(found)
                } catch { }
            }
            .disabled(working)
            .interactiveDismissDisabled(working)
            .navigationTitle(row == nil ? "Add account" : "Account settings")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.disabled(working) }
                ToolbarItem(placement: .confirmationAction) {
                    if working { ProgressView() } else {
                        Button(row == nil ? "Add" : "Save") { Task { await save() } }.disabled(!valid)
                    }
                }
            }
            .confirmationDialog("Remove this account?", isPresented: $removing, titleVisibility: .visible) {
                Button("Remove Connection", role: .destructive) { Task { await remove() } }
                Button("Cancel", role: .cancel) {}
            } message: {
                Text("MailMind will disconnect this address and remove its password. Mail on the server and existing local copies are kept.")
            }
        }
    }

    private func server(_ title: String, host: Binding<String>, port: Binding<String>, tls: Binding<AccountDraft.Security>,
                        prompt: String, tlsPort: String, startPort: String) -> some View {
        Section(title) {
            TextField(prompt, text: host).keyboardType(.URL).textInputAutocapitalization(.never).autocorrectionDisabled()
            Picker("Security", selection: tls) {
                Text("TLS").tag(AccountDraft.Security.tls)
                Text("STARTTLS").tag(AccountDraft.Security.starttls)
            }
            .onChange(of: tls.wrappedValue) { old, now in
                if port.wrappedValue == (old == .starttls ? startPort : tlsPort) { port.wrappedValue = now == .starttls ? startPort : tlsPort }
            }
            LabeledContent("Port") {
                TextField("Port", text: port).keyboardType(.numberPad).multilineTextAlignment(.trailing)
            }
        }
    }

    private func test() async {
        guard !working else { return }
        working = true
        error = nil
        result = nil
        defer { working = false }
        guard let body = draft.test else { return }
        do {
            let answer = try await SecretPost.post(core, API.Post.AccountsTest.self, body)
            switch answer {
            case .loggedIn: result = "Connection successful"
            case .couldntLogIn(let failure): error = failure.says
            }
        } catch { self.error = (error as? Problem)?.description ?? "The connection test failed." }
    }

    private func save() async {
        guard valid, !working else { return }
        working = true
        error = nil
        defer { working = false }
        do {
            if row == nil { _ = try await SecretPost.post(core, API.Post.AccountsAdd.self, draft.body) }
            else { _ = try await SecretPost.post(core, API.Post.AccountsEdit.self, draft.body) }
            draft.forgetPassword()
            core.woke()
            await changed()
        } catch { self.error = (error as? Problem)?.description ?? "Couldn’t save this account." }
    }

    private func remove() async {
        guard let email = row?.email, !working else { return }
        working = true
        defer { working = false }
        do {
            _ = try await core.post(API.Post.AccountsDelete.self, .init(deleteMail: false, email: email))
            await changed()
        } catch { self.error = (error as? Problem)?.description ?? "Couldn’t remove this account." }
    }
}
#endif
