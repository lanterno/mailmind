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
                        Text("Add an IMAP account to read and send mail on this device.")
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
                MobileAccountForm(core: core, row: item.row) {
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
    let changed: () async -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var email: String
    @State private var alias: String
    @State private var password = ""
    @State private var incoming: String
    @State private var outgoing: String
    @State private var imapPort: String
    @State private var smtpPort: String
    @State private var imapStartTLS: Bool
    @State private var smtpStartTLS: Bool
    @State private var working = false
    @State private var result: String?
    @State private var error: String?
    @State private var removing = false

    init(core: Core, row: API.AccountRow?, changed: @escaping () async -> Void) {
        self.core = core
        self.row = row
        self.changed = changed
        _email = State(initialValue: row?.email ?? "")
        _alias = State(initialValue: row?.alias ?? "")
        _incoming = State(initialValue: row?.host ?? "")
        _outgoing = State(initialValue: row?.smtpHost ?? "")
        _imapPort = State(initialValue: String(row?.port ?? 993))
        _smtpPort = State(initialValue: String(row?.smtpPort ?? 587))
        _imapStartTLS = State(initialValue: row?.starttls ?? false)
        _smtpStartTLS = State(initialValue: row?.smtpStarttls ?? true)
    }

    private var imap: Bool { row == nil || row?.type == "imap" }
    private var credential: JSONValue? {
        password.isEmpty ? nil : .object(["style": .string("keychain"), "value": .string(password)])
    }
    private var fields: API.AccountBody {
        .init(alias: alias, credential: credential, email: email.trimmingCharacters(in: .whitespacesAndNewlines),
              host: imap ? .string(incoming.trimmingCharacters(in: .whitespacesAndNewlines)) : nil,
              port: imap ? .number(Double(imapPort) ?? 993) : nil,
              smtpHost: imap ? .string(outgoing.trimmingCharacters(in: .whitespacesAndNewlines)) : nil,
              smtpPort: imap ? .number(Double(smtpPort) ?? 587) : nil,
              smtpStarttls: imap ? smtpStartTLS : nil, starttls: imap ? imapStartTLS : nil,
              type: .string(row?.type ?? "imap"))
    }

    private var valid: Bool {
        guard Addresses.looksLikeAddress(email), row != nil || !password.isEmpty else { return false }
        guard imap else { return true }
        return !incoming.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty &&
            UInt16(imapPort).map { $0 > 0 } == true && UInt16(smtpPort).map { $0 > 0 } == true
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("Email address", text: $email)
                        .keyboardType(.emailAddress).textContentType(.username)
                        .textInputAutocapitalization(.never).autocorrectionDisabled().disabled(row != nil)
                    TextField("Account name (optional)", text: $alias)
                    SecureField(row == nil ? "App password" : "New password (optional)", text: $password)
                        .textContentType(.password).privacySensitive()
                } header: {
                    Text("Mailbox")
                } footer: {
                    Text("Use your provider’s app password if required. MailMind keeps the password in this device’s Keychain.")
                }
                if imap {
                    server("Incoming mail", host: $incoming, port: $imapPort, tls: $imapStartTLS,
                           prompt: "IMAP hostname", tlsPort: "993", startPort: "143")
                    server("Outgoing mail", host: $outgoing, port: $smtpPort, tls: $smtpStartTLS,
                           prompt: "SMTP hostname (defaults to IMAP)", tlsPort: "465", startPort: "587")
                }
                Section {
                    Button(row != nil && password.isEmpty ? "Test Saved Connection" : "Test Connection") {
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
            .disabled(working)
            .interactiveDismissDisabled(working)
            .navigationTitle(row == nil ? "Add IMAP account" : "Account settings")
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

    private func server(_ title: String, host: Binding<String>, port: Binding<String>, tls: Binding<Bool>,
                        prompt: String, tlsPort: String, startPort: String) -> some View {
        Section(title) {
            TextField(prompt, text: host).keyboardType(.URL).textInputAutocapitalization(.never).autocorrectionDisabled()
            Picker("Security", selection: tls) {
                Text("TLS").tag(false)
                Text("STARTTLS").tag(true)
            }
            .onChange(of: tls.wrappedValue) { old, now in
                if port.wrappedValue == (old ? startPort : tlsPort) { port.wrappedValue = now ? startPort : tlsPort }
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
        let body = fields
        let draft = API.AccountDraft(credential: body.credential, email: body.email, host: body.host, port: body.port,
                                     smtpHost: body.smtpHost, smtpPort: body.smtpPort, smtpStarttls: body.smtpStarttls,
                                     starttls: body.starttls, type: body.type)
        do {
            let answer = try await SecretPost.post(core, API.Post.AccountsTest.self,
                                             credential == nil ? .init(email: email) : .init(draft: draft))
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
            if row == nil { _ = try await SecretPost.post(core, API.Post.AccountsAdd.self, fields) }
            else { _ = try await SecretPost.post(core, API.Post.AccountsEdit.self, fields) }
            password = ""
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
