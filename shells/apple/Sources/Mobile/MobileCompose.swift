#if os(iOS)
import SwiftUI
import UniformTypeIdentifiers
import UIKit

/// A native sheet over the same reply, draft and delivery contracts as the Mac composer.
struct MobileCompose: View {
    let core: Core
    let accounts: [API.AccountRow]
    let reply: API.MessageOpened?
    let didQueue: () -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var seed: ComposeSeed
    @State private var envelope: Envelope
    @State private var original: Envelope
    @State private var copies: Bool
    @State private var ready: Bool
    @State private var working = false
    @State private var loadingDraft = false
    @State private var preserving: Task<Void, Never>?
    @State private var lastSaved: Snapshot?
    @State private var waitingForDraftCopy = false
    @State private var conflict = false
    @State private var previousWording: String?
    @State private var scheduled = false
    @State private var delivery = Date.now.addingTimeInterval(3600)
    @State private var snippets: [API.Snippet] = []
    @State private var filePicker = false
    @State private var askClose = false
    @State private var sendWarning = ""
    @State private var confirmSend = false
    @State private var problem: String?
    @State private var idempotencyKey = UUID().uuidString
    @State private var files: [ComposeFile] = []
    @FocusState private var focus: Field?

    private enum Field { case to, subject, body }

    private struct Envelope: Equatable {
        var from: String
        var to: String
        var cc: String
        var bcc: String
        var subject: String
        var body: String

        init(_ seed: ComposeSeed, from: String, signature: String) {
            self.from = from
            to = seed.to.joined(separator: ", ")
            cc = seed.cc.joined(separator: ", ")
            bcc = seed.bcc.joined(separator: ", ")
            subject = seed.subject
            body = seed.body ?? (signature.isEmpty || seed.noSignature ? "" : "\n\n-- \n" + signature)
        }
    }

    private struct Snapshot: Equatable {
        let envelope: Envelope
        let files: [ComposeFile]
    }

    init(core: Core, accounts: [API.AccountRow], reply: API.MessageOpened?, mode: API.ComposeMode = .reply, didQueue: @escaping () -> Void) {
        self.core = core
        self.accounts = accounts
        self.reply = reply
        self.didQueue = didQueue
        let editing = reply?.isDraft == true
        let seed = reply.flatMap { editing ? nil : mode == .forward ? Seeds.forward($0, budget: API.Limits.attachBytes) : Seeds.reply($0, all: mode == .replyall,
                                                              mine: SendGuard.mineSet(accounts.compactMap(\.email))) } ?? ComposeSeed()
        let sender = Seeds.sendingAccount(for: reply?.account, among: accounts)
        let initial = Envelope(seed, from: sender?.email ?? "", signature: sender?.signature ?? "")
        _seed = State(initialValue: seed)
        _envelope = State(initialValue: initial)
        _original = State(initialValue: initial)
        _ready = State(initialValue: !editing)
        _copies = State(initialValue: !seed.cc.isEmpty || !seed.bcc.isEmpty)
    }

    private var current: Snapshot { Snapshot(envelope: envelope, files: files) }
    private var opened: Snapshot { Snapshot(envelope: original, files: seed.attachments) }
    private var dirty: Bool { current != opened || lastSaved != nil }
    private var senders: [API.AccountRow] { accounts.filter { !$0.disabled && $0.email?.isEmpty == false } }
    private var sender: API.AccountRow? { Seeds.sendingAccount(for: envelope.from, among: accounts) }
    private var title: String {
        if reply?.isDraft == true { return "Edit draft" }
        if seed.mode == .forward { return "Forward" }
        if seed.mode == .replyall { return "Reply All" }
        return reply == nil ? "New message" : "Reply"
    }

    var body: some View {
        NavigationStack {
            Group {
                if !ready {
                    if let problem {
                        ContentUnavailableView {
                            Label("Couldn’t open draft", systemImage: "exclamationmark.circle")
                        } description: { Text(problem) } actions: {
                            Button("Try Again") { Task { await loadDraft() } }
                        }
                    } else { ProgressView("Opening draft") }
                } else if senders.isEmpty {
                    ContentUnavailableView("No sending account", systemImage: "envelope",
                                           description: Text("Connect a mail account to send messages."))
                } else {
                    fields
                }
            }
            .navigationTitle(title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Close", systemImage: "xmark") {
                        if dirty { askClose = true } else { dismiss() }
                    }
                    .labelStyle(.iconOnly).disabled(working)
                }
                ToolbarItem(placement: .confirmationAction) {
                    if working { ProgressView() } else if ready, !senders.isEmpty {
                        Button("Send", systemImage: "arrow.up") { checkSend() }
                            .labelStyle(.iconOnly)
                            .disabled(sender == nil || [envelope.to, envelope.cc, envelope.bcc].allSatisfy(\.isEmpty))
                    }
                }
            }
            .confirmationDialog("Keep this draft?", isPresented: $askClose, titleVisibility: .visible) {
                Button("Save Draft") { Task { await submit(sending: false) } }
                Button("Discard Changes", role: .destructive) { Task { await discardChanges() } }
                Button("Keep Writing", role: .cancel) {}
            }
            .alert("Before you send", isPresented: $confirmSend) {
                Button("Keep Editing", role: .cancel) {}
                Button("Send Anyway") { Task { await submit(sending: true) } }
            } message: { Text(sendWarning) }
            .interactiveDismissDisabled(dirty || working)
            .task {
                if !ready { await loadDraft() }
                snippets = (try? await core.get(API.Get.Snippets.self).snippets) ?? []
                while !Task.isCancelled {
                    do { try await Task.sleep(for: .seconds(8)) } catch { return }
                    await preserveDraft()
                }
            }
            .onChange(of: accounts) { _, available in
                envelope.from = Seeds.sendingAccount(for: envelope.from, among: available)?.email ?? ""
            }
            .background { DraftSceneObserver(preserve: preserveBeforeSuspension) }
        }
    }

    private var fields: some View {
        Form {
            Section {
                Picker("From", selection: $envelope.from) {
                    if sender == nil { Text("Choose an account").tag("") }
                    ForEach(senders, id: \.email) { account in
                        if let email = account.email { Text(email).tag(email) }
                    }
                }
                .onChange(of: envelope.from) { previous, current in
                    guard seed.body == nil else { return }
                    let old = accounts.first { $0.email == previous }?.signature ?? ""
                    let new = accounts.first { $0.email == current }?.signature ?? ""
                    let kept = Seeds.signatureKept(envelope.body, signature: old)
                    if !kept.isEmpty { envelope.body.removeLast(kept.count) }
                    if !new.isEmpty { envelope.body += "\n\n-- \n" + new }
                }
                if sender == nil {
                    Text("The original account is unavailable. Choose a From account to save or send this message.")
                        .font(.footnote).foregroundStyle(.secondary)
                }
                HStack {
                    recipient("To", text: $envelope.to).focused($focus, equals: .to)
                    if !copies { Button("Cc/Bcc") { copies = true }.font(.subheadline) }
                }
                if copies {
                    recipient("Cc", text: $envelope.cc)
                    recipient("Bcc", text: $envelope.bcc)
                }
                TextField("Subject", text: $envelope.subject).font(.headline).focused($focus, equals: .subject)
            }

            Section {
                TextField("Write your message", text: $envelope.body, axis: .vertical)
                    .lineLimit(7...)
                    .focused($focus, equals: .body)
                    .accessibilityLabel("Message")
                ForEach(Array(files.enumerated()), id: \.offset) { index, file in
                    HStack {
                        Label(file.filename, systemImage: "doc").font(.subheadline)
                        Spacer()
                        Button("Remove \(file.filename)", systemImage: "minus.circle") {
                            files.remove(at: index)
                            if let cid = file.cid { envelope.body = Pictures.withoutMark(envelope.body, cid: cid) }
                        }
                        .labelStyle(.iconOnly).buttonStyle(.borderless)
                    }
                }
                Button("Attach File", systemImage: "paperclip") { filePicker = true }
            }
            Section {
                if !snippets.isEmpty {
                    Menu("Insert snippet") {
                        ForEach(snippets, id: \.trigger) { snippet in
                            Button(snippet.trigger) { envelope.body += snippet.text }
                        }
                    }
                }
                Menu("Writing tools", systemImage: "sparkles") {
                    if seed.mode == .reply || seed.mode == .replyall {
                        Button("Draft a reply") { Task { await assist(nil) } }
                    }
                    ForEach([API.RewriteOp.shorten, .elaborate, .formal, .friendly, .fix], id: \.self) { op in
                        Button(op.rawValue.capitalized) { Task { await assist(op) } }.disabled(envelope.body.isEmpty)
                    }
                }
                if let previousWording {
                    Button("Restore previous wording") { envelope.body = previousWording; self.previousWording = nil }
                }
            } footer: { Text("Rewrite sends your draft to your AI provider. Draft a reply uses the conversation. Review the result before sending.") }
            Section {
                Toggle("Send later", isOn: $scheduled)
                if scheduled { DatePicker("Delivery", selection: $delivery, in: Date.now...) }
            }
            if !seed.note.isEmpty { Section { Text(seed.note).font(.footnote) } }
            if let quote = seed.quote, !quote.text.isEmpty {
                Section {
                    DisclosureGroup("Quoted message") { Text(quote.text).font(.subheadline).textSelection(.enabled) }
                }
            }
            if let problem { Section { Label(problem, systemImage: "exclamationmark.circle").foregroundStyle(.red) } }
        }
        .disabled(working)
        .scrollDismissesKeyboard(.interactively)
        .fileImporter(isPresented: $filePicker, allowedContentTypes: [.item]) { result in
            if case .success(let url) = result { Task { await attach(url) } }
        }
    }

    private func recipient(_ label: String, text: Binding<String>) -> some View {
        HStack(spacing: 8) {
            Text(label).accessibilityHidden(true)
            TextField("Email address", text: text, axis: .vertical)
                .accessibilityLabel(label).keyboardType(.emailAddress)
                .textInputAutocapitalization(.never).autocorrectionDisabled()
        }
    }

    private func loadDraft() async {
        guard let reply, !loadingDraft else { return }
        loadingDraft = true
        problem = nil
        defer { loadingDraft = false }
        do {
            let draft = try await core.post(API.Post.DraftResume.self, .init(folder: reply.folder, key: reply.key, uid: reply.uid))
            let loaded = Seeds.resumed(draft)
            seed = loaded
            files = loaded.attachments
            let sender = Seeds.sendingAccount(for: draft.account, among: accounts)
            envelope = Envelope(loaded, from: sender?.email ?? "", signature: "")
            original = envelope
            copies = !draft.cc.isEmpty || !draft.bcc.isEmpty
            ready = true
        } catch { problem = (error as? Problem)?.description ?? "Try opening the draft again." }
    }

    private func assist(_ operation: API.RewriteOp?) async {
        guard !working else { return }
        working = true
        defer { working = false }
        do {
            let text: String
            if let operation {
                text = try await core.post(API.Post.AiRewrite.self, .init(op: operation, text: envelope.body)).text
            } else if let reply {
                text = try await core.post(API.Post.AiDraftReply.self, .init(account: envelope.from, folder: reply.folder,
                    key: reply.key, uid: reply.uid)).body
            } else { return }
            guard !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return }
            previousWording = envelope.body
            envelope.body = text
        } catch { problem = mobileProblem(error) }
    }

    private func checkSend() {
        guard !working else { return }
        problem = nil
        let to = Addresses.split(envelope.to), cc = Addresses.split(envelope.cc), bcc = Addresses.split(envelope.bcc)
        let recipients = to + cc + bcc
        guard !recipients.isEmpty else { problem = "Enter a recipient."; focus = .to; return }
        if let invalid = recipients.first(where: { !Addresses.looksLikeAddress($0) }) {
            problem = "Check this address: \(invalid)"
            return
        }
        let senderSignature = sender?.signature ?? ""
        let redirect = seed.redirect.map { SendGuard.Snapshot.Redirect(to: $0.to, sender: $0.sender, stranger: true) }
        let snapshot = SendGuard.Snapshot(mode: seed.mode, subject: envelope.subject, subject0: original.subject,
                                          body: envelope.body, sigBlock: Seeds.signatureKept(envelope.body, signature: senderSignature),
                                          nAttach: files.count, fwdAttach: seed.fwdAttach, reading: [], sendAfter: scheduled ? Int(delivery.timeIntervalSince1970) : 0,
                                          now: Int(AppSeams.clock.now.timeIntervalSince1970), to: to.map(Addresses.recipient),
                                          cc: cc.map(Addresses.recipient), mine: accounts.compactMap(\.email),
                                          autoCc: seed.autoCc, fresh: [], redirect: redirect, ack: .init())
        let warnings = SendGuard.check(snapshot)
        if SendGuard.hard(warnings) {
            problem = warnings.map { $0.line(when: { SendTimes.words($0) }).text }.joined(separator: "\n")
        } else if SendGuard.blocks(warnings) {
            sendWarning = warnings.map { $0.line().text }.joined(separator: "\n")
            confirmSend = true
        } else { Task { await submit(sending: true) } }
    }

    /// Only this composer's changed fields enter the local journal. A send or a manual
    /// save waits for this checkpoint so both operations use the same draft ID and version.
    private func preserveDraft(beforeSuspension: Bool = false) async {
        while let preserving { await preserving.value }
        guard ready, !working, !conflict, !Task.isCancelled, sender != nil,
              current != (lastSaved ?? opened) || (beforeSuspension && waitingForDraftCopy) else { return }
        let snapshot = current
        let signature = Seeds.signatureKept(envelope.body, signature: sender?.signature ?? "")
        let written = envelope.body.dropLast(signature.count).trimmingCharacters(in: .whitespacesAndNewlines)
        let hasContent = !files.isEmpty || [envelope.to, envelope.cc, envelope.bcc, envelope.subject, written]
            .contains { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
        guard hasContent else { return }
        let task = Task { @MainActor in
            do {
                _ = try await save(snapshot, autosave: !beforeSuspension)
            } catch {
                reportSaveFailure(error)
            }
            preserving = nil
        }
        preserving = task
        await task.value
    }

    private func preserveBeforeSuspension() {
        guard ready, !working, sender != nil, current != (lastSaved ?? opened) || waitingForDraftCopy else { return }
        let app = UIApplication.shared
        var grant: UIBackgroundTaskIdentifier = .invalid
        let finish: @MainActor @Sendable () -> Void = {
            if grant != .invalid { app.endBackgroundTask(grant); grant = .invalid }
        }
        grant = app.beginBackgroundTask(withName: "Save MailMind draft", expirationHandler: finish)
        Task { @MainActor in
            await preserveDraft(beforeSuspension: true)
            finish()
        }
    }

    @discardableResult
    private func save(_ snapshot: Snapshot, autosave: Bool) async throws -> Bool {
        let value = snapshot.envelope
        guard let address = Seeds.sendingAccount(for: value.from, among: accounts)?.email else { return false }
        let saved = try await core.post(API.Post.Draft.self, .init(account: address, attachments: snapshot.files.map(\.sent),
            autosave: autosave, baseVersion: seed.version, bcc: .strings(Addresses.split(value.bcc)),
            cc: .strings(Addresses.split(value.cc)), draftId: seed.draftId, idempotencyKey: idempotencyKey,
            mode: seed.mode, originalKey: seed.origKey, resume: seed.resume?.sent, subject: value.subject,
            text: value.body, to: .strings(Addresses.split(value.to))))
        guard case .draftSaved(let result) = saved else { return false }
        seed.draftId = result.draftId
        seed.version = result.version
        if seed.resume == nil, let resume = result.resume {
            seed.resume = ResumeFields(inReplyTo: resume.inReplyTo, references: resume.references, tailText: resume.tailText)
        }
        lastSaved = snapshot
        waitingForDraftCopy = !result.pushed
        conflict = false
        problem = nil
        return true
    }

    private func reportSaveFailure(_ error: Error) {
        if (error as? Problem)?.status == 409 {
            conflict = true
            problem = "This draft changed elsewhere. Your text is still here."
        } else {
            problem = (error as? Problem)?.description ?? "Couldn’t save the draft. Your text is still here."
        }
    }

    private func discardChanges() async {
        guard !working else { return }
        working = true
        defer { working = false }
        if let preserving { await preserving.value }
        do {
            if lastSaved != nil, let id = seed.draftId {
                if reply?.isDraft == true {
                    // Restore the opened draft. Its body and its files predate this editing session.
                    if lastSaved != opened {
                        guard try await save(opened, autosave: false) else {
                            problem = "Couldn’t restore the original draft."
                            return
                        }
                    }
                } else {
                    _ = try await core.post(API.Post.Draft.self, .init(delete: true, draftId: id))
                }
            }
            dismiss()
        } catch { reportSaveFailure(error) }
    }

    private func submit(sending: Bool) async {
        guard ready, !working else { return }
        guard let address = sender?.email else {
            problem = "Choose a From account first."
            return
        }
        working = true
        problem = nil
        defer { working = false }
        if let preserving { await preserving.value }
        do {
            if sending {
                _ = try await core.post(API.Post.Send.self, .init(account: address, attachments: files.map(\.sent),
                    bcc: .strings(Addresses.split(envelope.bcc)), cc: .strings(Addresses.split(envelope.cc)),
                    draftId: seed.draftId, idempotencyKey: idempotencyKey, mode: seed.mode,
                    originalKey: seed.origKey, resume: seed.resume?.sent, sendAfter: scheduled ? Int(delivery.timeIntervalSince1970) : nil, subject: envelope.subject, text: envelope.body,
                    to: .strings(Addresses.split(envelope.to))))
                didQueue()
            } else if try await !save(current, autosave: false) {
                problem = "There’s nothing to save."
                return
            }
            dismiss()
        } catch {
            if sending { problem = (error as? Problem)?.description ?? "Couldn’t queue the message. Your text is still here." }
            else { reportSaveFailure(error) }
        }
    }

    private func attach(_ url: URL) async {
        guard !working else { return }
        working = true
        defer { working = false }
        let room = API.Limits.attachBytes - files.reduce(0) { $0 + $1.size }
        do {
            let attachment = try await Task.detached {
                let scoped = url.startAccessingSecurityScopedResource()
                defer { if scoped { url.stopAccessingSecurityScopedResource() } }
                let values = try url.resourceValues(forKeys: [.contentTypeKey, .fileSizeKey, .isRegularFileKey])
                guard values.isRegularFile == true,
                      let size = values.fileSize, size <= room else { throw AttachmentError.tooLarge }
                let handle = try FileHandle(forReadingFrom: url)
                defer { try? handle.close() }
                let data = try handle.read(upToCount: max(room + 1, 1)) ?? Data()
                guard data.count <= room else { throw AttachmentError.tooLarge }
                return ComposeFile(filename: url.lastPathComponent,
                                   contentType: values.contentType?.preferredMIMEType ?? "application/octet-stream",
                                   size: data.count, base64: data.base64EncodedString())
            }.value
            files.append(attachment)
            problem = nil
        } catch AttachmentError.tooLarge {
            problem = "These attachments exceed the \(ByteCountFormatter.string(fromByteCount: Int64(API.Limits.attachBytes), countStyle: .file)) limit."
        } catch { problem = "Couldn’t read this attachment." }
    }

    private enum AttachmentError: Error { case tooLarge }
}
/// Flush only the composer whose own window is leaving the foreground.
private struct DraftSceneObserver: UIViewRepresentable {
    let preserve: @MainActor () -> Void

    func makeUIView(context: Context) -> Observer {
        let view = Observer()
        view.isUserInteractionEnabled = false
        view.isAccessibilityElement = false
        return view
    }

    func updateUIView(_ view: Observer, context: Context) { view.preserve = preserve }

    final class Observer: UIView {
        var preserve: (@MainActor () -> Void)?

        override func didMoveToWindow() {
            super.didMoveToWindow()
            let center = NotificationCenter.default
            center.removeObserver(self, name: UIScene.willDeactivateNotification, object: nil)
            if let scene = window?.windowScene {
                center.addObserver(self, selector: #selector(leavingForeground),
                                   name: UIScene.willDeactivateNotification, object: scene)
            }
        }

        @objc private func leavingForeground() { preserve?() }
    }
}
#endif
