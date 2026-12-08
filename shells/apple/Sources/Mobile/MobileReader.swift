#if os(iOS)
import SwiftUI
import UniformTypeIdentifiers
import WebKit

private struct MobileSuggestions: View {
    let copy: MailCopy
    let found: API.Extracted
    let cards: SuggestionCards
    let export: (API.EventFile) -> Void
    @State private var saved: Set<Int> = []
    @State private var busy = false
    @State private var problem: String?

    var body: some View {
        GroupBox("Suggested dates and tasks") {
            VStack(alignment: .leading, spacing: 12) {
                Text(found.events.isEmpty && found.tasks.isEmpty ? "No dates or tasks found." : "Review each suggestion before adding it.")
                    .font(.subheadline).foregroundStyle(.secondary)
                ForEach(Array(found.tasks.enumerated()), id: \.offset) { index, task in
                    Text(task.title).font(.headline)
                    if let due = task.due { Text(due).font(.caption) }
                    Button(saved.contains(index) ? "Task added" : "Add task") {
                        Task {
                            busy = true
                            defer { busy = false }
                            do {
                                try await cards.addTask(from: copy, title: task.title, due: task.due ?? "")
                                saved.insert(index)
                            } catch { problem = mobileProblem(error) }
                        }
                    }.disabled(busy || saved.contains(index))
                }
                ForEach(Array(found.events.enumerated()), id: \.offset) { _, event in
                    Text(event.title).font(.headline)
                    Text(EventWhen.long(start: event.start, allDay: event.allDay))
                    if !event.place.isEmpty { Text(event.place).font(.caption) }
                    Button("Save calendar file") {
                        Task {
                            busy = true
                            defer { busy = false }
                            do {
                                export(try await cards.event(from: copy, title: event.title, start: event.start,
                                    end: event.end ?? "", place: event.place))
                            } catch { problem = mobileProblem(error) }
                        }
                    }.disabled(busy)
                }
                if let problem { Text(problem).foregroundStyle(.secondary) }
            }.frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

/// Read one specific mailbox copy, including its envelope and attachments.
struct MobileReader: View {
    let core: Core
    let copy: MailCopy
    let markedRead: (MailCopy) -> Void
    let reply: (API.MessageOpened, API.ComposeMode) -> Void
    @State private var notices = DeskNotices()
    @State private var invitations: InviteReplies?
    @State private var attention: AttentionModel?
    @State private var suggestions: SuggestionCards?
    @State private var summaries: SummaryCards?
    @State private var opened: API.MessageOpened?
    @State private var problem: String?
    @State private var details = false
    @State private var attachment: MobileFile?
    @State private var filename = ""
    @State private var exporting = false
    @State private var downloading: String?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        Group {
            if let opened {
                ScrollView {
                    VStack(alignment: .leading, spacing: 20) {
                        Text(opened.subject.flatMap { $0.isEmpty ? nil : $0 } ?? "No subject")
                            .font(.system(.largeTitle, design: .default, weight: .semibold))
                    .tracking(-0.6)
                            .textSelection(.enabled).accessibilityAddTraits(.isHeader)
                        VStack(alignment: .leading, spacing: 12) {
                            Button {
                                withAnimation(reduceMotion ? nil : .easeInOut(duration: 0.18)) { details.toggle() }
                            } label: {
                                HStack(spacing: 12) {
                                    MobileAvatar(name: opened.fromName, address: opened.fromAddr)
                                    VStack(alignment: .leading, spacing: 3) {
                                        Text(opened.fromName.flatMap { $0.isEmpty ? nil : $0 } ?? opened.fromAddr ?? "Sender")
                                            .font(.headline)
                                        Text(MessageWhen.date(opened.date)?.formatted(date: .abbreviated, time: .shortened) ?? opened.date)
                                            .font(.caption).foregroundStyle(.secondary)
                                    }
                                    Spacer()
                                    Image(systemName: "chevron.down").font(.caption.weight(.semibold))
                                        .rotationEffect(.degrees(details ? 180 : 0))
                                }
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityHint(details ? "Hide message details" : "Show addresses and recipients")
                            if details {
                                if let from = opened.fromAddr { line("From", from) }
                                line("To", opened.to)
                                if !opened.cc.isEmpty { line("Cc", opened.cc) }
                                line("Date", opened.date)
                                line("Mailbox", opened.account)
                            }
                        }
                        .animation(reduceMotion ? nil : .snappy(duration: 0.22), value: details)
                        if let invite = opened.invite, let invitations {
                            GroupBox("Calendar invitation") {
                                VStack(alignment: .leading, spacing: 8) {
                                    Text(invite.summary).font(.headline)
                                    Text(invite.when)
                                    if !invite.location.isEmpty { Text(invite.location) }
                                    if (invite.method == "REQUEST" || invite.method.isEmpty) && !(invite.organizer.email ?? "").isEmpty {
                                        switch invitations.said[copy] {
                                        case .sending: ProgressView()
                                        case .queued(let response, _):
                                            Button("Undo " + InviteReplies.words(response.decision)) { Task { await invitations.undo(copy) } }
                                        case .sent(let response): Text(InviteReplies.words(response.decision))
                                        default:
                                            Menu("Respond") {
                                                ForEach(API.RsvpDecision.allCases, id: \.self) { choice in
                                                    Button(choice.rawValue.capitalized) { Task { await invitations.reply(to: copy, choice) } }
                                                }
                                            }.buttonStyle(.glass)
                                        }
                                    }
                                }
                            }
                        }
                        if let notice = notices.shown { Text(notice.text).font(.callout) }
                        if let suggestions, let card = suggestions.card(for: copy) {
                            switch card {
                            case .reading: ProgressView("Finding dates and tasks")
                            case .failed(let reason): Text(reason)
                            case .found(let found):
                                MobileSuggestions(copy: copy, found: found, cards: suggestions) { event in
                                    attachment = MobileFile(data: Data(event.ics.utf8))
                                    filename = event.filename
                                    exporting = true
                                }.id(copy)
                            }
                        }
                        if let card = summaries?.card(for: copy) {
                            switch card {
                            case .writing: ProgressView("Summarizing conversation")
                            case .failed(let reason): Text(reason)
                            case .written(let summary):
                                GroupBox("AI summary") {
                                    VStack(alignment: .leading, spacing: 8) {
                                        Text(summary.tldr).font(.headline)
                                        ForEach(Array(summary.points.enumerated()), id: \.offset) { Text($0.element) }
                                        if !summary.action.isEmpty { Text(summary.action).italic() }
                                    }
                                }
                            }
                        }
                        Divider()
                        if let body = opened.text, !body.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                            Text(verbatim: body).font(.body).lineSpacing(4).textSelection(.enabled)
                        }
                        if opened.hasHtml {
                            NavigationLink {
                                MobileFormattedMail(core: core, copy: copy, opened: opened, markedRead: markedRead)
                            } label: {
                                Label("View formatted message", systemImage: "doc.richtext")
                            }
                        }
                        if opened.text?.isEmpty != false && !opened.hasHtml && opened.attachments.isEmpty {
                            Text("This message has no body.").foregroundStyle(.secondary)
                        }
                        if !opened.attachments.isEmpty {
                            Divider()
                            Text("Attachments").font(.headline)
                            ForEach(opened.attachments, id: \.partId) { part in
                                Button { Task { await download(part) } } label: {
                                    HStack(spacing: 12) {
                                        Image(systemName: "paperclip")
                                        VStack(alignment: .leading) {
                                            Text(part.filename.isEmpty ? "Attachment" : part.filename)
                                            Text(ByteCountFormatter.string(fromByteCount: Int64(part.size), countStyle: .file))
                                                .font(.caption).foregroundStyle(.secondary)
                                        }
                                        Spacer()
                                        if downloading == part.partId { ProgressView() } else { Image(systemName: "arrow.down.to.line") }
                                    }
                                }.disabled(downloading != nil)
                            }
                        }
                    }
                    .frame(maxWidth: 620, alignment: .leading)
                    .padding(.horizontal, 22).padding(.vertical)
                    .frame(maxWidth: .infinity)
                }
                .modifier(MobileReadDwell(core: core, copy: copy, markedRead: markedRead))
                .toolbar {
                    ToolbarItem(placement: .primaryAction) {
                        Button(opened.isDraft == true ? "Edit Draft" : "Reply",
                               systemImage: opened.isDraft == true ? "square.and.pencil" : "arrowshape.turn.up.left") { reply(opened, .reply) }
                    }
                    ToolbarItem {
                        Menu("Message actions", systemImage: "ellipsis.circle") {
                            if opened.isDraft != true {
                                Button("Reply All", systemImage: "arrowshape.turn.up.left.2") { reply(opened, .replyall) }
                                Button("Forward", systemImage: "arrowshape.turn.up.right") { reply(opened, .forward) }
                            }
                            if let attention {
                                Menu("Snooze", systemImage: "clock") {
                                    ForEach(API.SnoozePreset.allCases, id: \.self) { preset in
                                        Button(Snoozing.words(preset)) { Task { await attention.snooze([copy], .preset(preset)) } }
                                    }
                                    Button("Bring back now") { Task { await attention.unsnooze([copy]) } }
                                }
                                Menu("Conversation", systemImage: "bubble.left.and.bubble.right") {
                                    Button("Mute") { Task { await attention.mute([copy]) } }
                                    Button("Unmute") { Task { await attention.unmute([copy]) } }
                                    Button("Save to Reply Later") { Task { await attention.replyLater([copy]) } }
                                    Button("Mark Reply Later done") { Task { await attention.replyLaterDone([copy]) } }
                                    Button("Dismiss follow-up") { Task { await attention.dismissFollowup([copy]) } }
                                }.disabled(attention.acting)
                            }
                            Button("Find dates and tasks", systemImage: "calendar.badge.clock") {
                                Task { await suggestions?.find(in: copy) }
                            }
                            Button("Summarize conversation", systemImage: "sparkles") {
                                let model = summaries ?? SummaryCards(link: CoreLink(core))
                                summaries = model
                                Task { await model.summarize(copy) }
                            }
                        }
                    }
                }
            } else if let problem {
                ContentUnavailableView {
                    Label("Couldn’t open this message", systemImage: "envelope.badge")
                } description: { Text(problem) } actions: {
                    Button("Try Again") { Task { await load() } }
                }
            } else { ProgressView("Opening message") }
        }
        .navigationTitle("Message").navigationBarTitleDisplayMode(.inline)
        .task(id: copy) {
            suggestions = SuggestionCards(link: CoreLink(core))
            invitations = InviteReplies(link: CoreLink(core), notices: notices)
            attention = AttentionModel(link: CoreLink(core), notices: notices)
            await load()
        }
        .fileExporter(isPresented: $exporting, document: attachment, contentType: .data, defaultFilename: filename) { result in
            if case .failure(let error) = result { problem = error.localizedDescription }
            attachment = nil
        }
        .alert("Attachment", isPresented: Binding(get: { opened != nil && problem != nil }, set: { if !$0 { problem = nil } })) {
            Button("OK") {}
        } message: { Text(problem ?? "") }
    }

    private func line(_ title: LocalizedStringKey, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).font(.caption.weight(.semibold)).foregroundStyle(.secondary)
            Text(verbatim: value).font(.subheadline).textSelection(.enabled)
        }
    }

    private func load() async {
        problem = nil
        do {
            let read = try await core.get(API.Get.MessageBody.self, ["key": String(copy.key), "folder": copy.folder, "uid": String(copy.uid)])
            guard !Task.isCancelled else { return }
            switch read {
            case .messageOpened(let message): opened = message
            case .prefetched: problem = "The message is still being downloaded."
            }
        } catch { if !Task.isCancelled { problem = mobileProblem(error) } }
    }

    private func download(_ part: API.AttachmentPart) async {
        guard downloading == nil else { return }
        downloading = part.partId
        defer { downloading = nil }
        do {
            let file = try await core.document(API.Get.MessageAttachment.self, ["key": String(copy.key), "folder": copy.folder,
                "uid": String(copy.uid), "part_id": part.partId])
            filename = (part.filename as NSString).lastPathComponent
            attachment = MobileFile(data: file.data)
            exporting = true
        } catch { problem = mobileProblem(error) }
    }
}

/// The plain and formatted readers both count as reading the copy. SwiftUI cancels the dwell when the reader leaves.
private struct MobileReadDwell: ViewModifier {
    let core: Core
    let copy: MailCopy
    let markedRead: (MailCopy) -> Void
    @Environment(\.scenePhase) private var phase

    func body(content: Content) -> some View {
        content.task(id: phase) {
            guard phase == .active else { return }
            do {
                try await Task.sleep(for: .milliseconds(1200))
                let row = try await core.get(API.Get.MessageRow.self, ["account": copy.account, "folder": copy.folder,
                    "uid": String(copy.uid), "key": String(copy.key)]).row
                guard !row.seen, MailCopy(row) == copy else { return }
                let profile = try await core.get(API.Get.Digest.self).profile
                try Task.checkCancellation()
                guard profile != "read-only" else { return }
                let result = try await core.post(API.Post.Seen.self,
                                                 API.SeenBody(folder: copy.folder, key: copy.key, seen: true, uid: copy.uid))
                if result.ok && result.msg != "cancelled" { markedRead(copy) }
            } catch {
                // Opening mail still succeeds if its status cannot be read or updated.
            }
        }
    }
}

private struct MobileFile: FileDocument {
    static var readableContentTypes: [UTType] { [.data] }
    let data: Data

    init(data: Data) { self.data = data }
    init(configuration: ReadConfiguration) throws { data = configuration.file.regularFileContents ?? Data() }
    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper { FileWrapper(regularFileWithContents: data) }
}

/// Display the core's sanitized, CSP-protected document with scripting and remote requests disabled. Its remote
/// images load only on a person's say: for this message while MailMind runs (`ShownImages`), or always for its sender,
/// which the server keeps (`ImageSenders`), as the Mac's trust line offers them.
private struct MobileFormattedMail: View {
    let core: Core
    let copy: MailCopy
    let opened: API.MessageOpened
    let markedRead: (MailCopy) -> Void
    var shownImages = ShownImages.shared
    var imageSenders = ImageSenders.shared
    @State private var answer: FrameRead?
    @State private var problem: String?
    @State private var link: URL?
    /// Why the choice for this sender's images couldn't be kept, in the server's words.
    @State private var imagesProblem: String?
    @State private var remembering = false
    @Environment(\.openURL) private var openURL

    private var images: RemoteImages {
        .of(opened, copy: copy, shown: shownImages, senders: imageSenders)
    }
    /// The sender a person may say it of: never yourself, from the account the message is in.
    private var sender: String? {
        ImageSenders.rememberable(opened, mine: SendGuard.mineSet([opened.account]))
    }
    private var url: URL? { ReaderModel.frameURL(copy, images: images.load) }

    var body: some View {
        Group {
            if let answer, let url, answer.url == url {
                MobileWebDocument(url: url, answer: answer.answer, designed: opened.designed) { link = $0 }
                    .id(url)
                    .modifier(MobileReadDwell(core: core, copy: copy, markedRead: markedRead))
            } else if let problem {
                ContentUnavailableView("Couldn’t display this message", systemImage: "doc", description: Text(problem))
            } else { ProgressView() }
        }
        .safeAreaInset(edge: .bottom) { trust }
        .navigationTitle("Formatted message").navigationBarTitleDisplayMode(.inline)
        .confirmationDialog("Open this link?", isPresented: Binding(get: { link != nil }, set: { if !$0 { link = nil } }),
                            titleVisibility: .visible, presenting: link) { url in
            Button("Open Link") { openURL(url) }
            Button("Cancel", role: .cancel) {}
        } message: { Text(verbatim: $0.absoluteString) }
        .task(id: url) {
            // Asked again with the images once a person says to show them.
            guard let url, let target = FrameScheme.target(of: url) else { return }
            let read = await core.send("GET", target, Data())
            guard !Task.isCancelled else { return }
            if (200..<300).contains(read.status) { answer = FrameRead(url: url, answer: read) }
            else { problem = Problem(read).description }
        }
    }

    private struct FrameRead {
        let url: URL
        let answer: CoreAnswer
    }

    /// The trust line: that the frame is a sandbox and what it kept out, and the images a tap away, for this message
    /// or for every one from its sender.
    @ViewBuilder private var trust: some View {
        if images != .none || imagesProblem != nil {
            VStack(alignment: .leading, spacing: 6) {
                Label(images.sandbox, systemImage: "checkmark.shield").font(.footnote).foregroundStyle(.secondary)
                HStack {
                    if case .held = images {
                        Button("Show images") { shownImages.show(copy) }
                            .accessibilityHint("Loading a remote image can let the sender know you opened this email")
                    }
                    if let sender {
                        switch images {
                        case .held, .shown:
                            Button("Always for this sender") { remember(sender, true) }
                                .accessibilityHint("Show images in every message from \(sender), now and from now on")
                        case .always:
                            Button("Stop") { remember(sender, false) }
                                .accessibilityHint("Hold this sender’s images back again until you ask for them")
                        case .none:
                            EmptyView()
                        }
                    }
                }
                .buttonStyle(.bordered).controlSize(.small).disabled(remembering)
                if let imagesProblem { Text(imagesProblem).font(.footnote).foregroundStyle(.red) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal).padding(.vertical, 10)
            .background(.bar)
        }
    }

    /// Always show `address`'s images, or stop: the server keeps it, and the document loads again as it now stands.
    private func remember(_ address: String, _ allow: Bool) {
        let senders = imageSenders, core = core
        remembering = true
        Task {
            defer { remembering = false }
            do {
                try await senders.set(address, allow: allow, routes: core)
                imagesProblem = nil
            } catch {
                imagesProblem = DeskRefusal.words(error, else: String(localized: "Couldn’t keep that for this sender"))
            }
        }
    }
}

/// WebKit receives the original response headers, including the core’s sandbox and content security policy.
/// Only the one requested local document is served. Following an external link requires a separate user action.
/// The document is given its look before WebKit reads it (`MailSheet.phoneDocument`): a mail its sender laid out
/// (`designed`) on a white sheet in its own colours and type, a letter at a reading measure. A mail laid out wider
/// than the screen is loaded again at its own width, which WebKit draws smaller to show whole, its type with the
/// rest (`MailSheet.viewport`), never cut off.
private struct MobileWebDocument: UIViewRepresentable {
    let url: URL
    let answer: CoreAnswer
    let designed: Bool
    let link: (URL) -> Void

    /// The web view, which says when its width changes: a turned device or a resized window lays the mail out again.
    final class FrameView: WKWebView {
        var resized: (@MainActor () -> Void)?
        private var width: CGFloat = 0

        override func layoutSubviews() {
            super.layoutSubviews()
            guard bounds.width != width else { return }
            width = bounds.width
            resized?()
        }
    }

    @MainActor final class Coordinator: NSObject, WKNavigationDelegate, WKURLSchemeHandler {
        let document: MobileWebDocument
        /// The width the mail was found laid out at where that is wider than the screen, or nil.
        private var own: CGFloat?
        /// The width the document is laid out at where the mail is wider than the screen, or nil for the screen's.
        private var laidOut: CGFloat?
        /// How far down the mail the reader was as it was loaded again at another width (`MailSheet.place`).
        private var place: CGFloat?
        init(_ document: MobileWebDocument) { self.document = document }

        /// Lay the mail out at its own width if it was found wider than the screen, so it is drawn smaller to show
        /// whole, or at the screen's again where the screen is now wide enough (`MailSheet.phoneWidth`). Either
        /// loads the document again, with the viewport that says so, where the reader was in it.
        func fit(_ view: WKWebView) {
            let frame = view.bounds.width
            guard frame > 0 else { return }
            if let own {
                let width = MailSheet.phoneWidth(frame: frame, laidOut: own, measured: nil)
                if width == nil { self.own = nil }
                if width != laidOut {
                    laidOut = width
                    load(view)
                }
                return
            }
            Task {
                let said = try? await view.callAsyncJavaScript(FrameFit.question, arguments: [:], in: nil,
                                                               contentWorld: FrameFit.world)
                // Another fit may have laid it out wider while this one asked, and a frame that changed meanwhile
                // was measured again by the fit its change called: the layout's width is the old frame's.
                guard own == nil, view.bounds.width == frame, let measured = FrameFit.width(said),
                      let wide = MailSheet.phoneWidth(frame: frame, laidOut: nil, measured: measured) else { return }
                own = measured
                laidOut = wide
                load(view)
            }
        }

        /// The document loaded again, at the width `laidOut` says, keeping how far down the reader was.
        private func load(_ view: WKWebView) {
            let scroll = view.scrollView
            place = MailSheet.place(offset: scroll.contentOffset.y, inset: scroll.adjustedContentInset.top,
                                    height: scroll.contentSize.height)
            view.load(URLRequest(url: document.url))
        }

        func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
            if let place {
                self.place = nil
                let scroll = webView.scrollView
                let inset = scroll.adjustedContentInset
                let y = MailSheet.offset(place: place, height: scroll.contentSize.height,
                                         visible: scroll.bounds.height - inset.top - inset.bottom, inset: inset.top)
                scroll.setContentOffset(CGPoint(x: scroll.contentOffset.x, y: y), animated: false)
            }
            // Laid out, with its images, and one with no size given may have widened it.
            fit(webView)
        }

        func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction) async -> WKNavigationActionPolicy {
            guard let url = action.request.url else { return .cancel }
            if action.navigationType == .linkActivated {
                if ["https", "http", "mailto"].contains(url.scheme?.lowercased() ?? "") { document.link(url) }
                return .cancel
            }
            return url == document.url && action.targetFrame?.isMainFrame == true ? .allow : .cancel
        }

        func webView(_ webView: WKWebView, start task: any WKURLSchemeTask) {
            guard task.request.url == document.url else {
                task.didFailWithError(URLError(.unsupportedURL))
                return
            }
            var fields = [String: String]()
            for header in document.answer.headers where header.name.lowercased() != "content-length" {
                fields[header.name] = header.value
            }
            let body = MailSheet.phoneDocument(String(decoding: document.answer.body, as: UTF8.self),
                                               designed: document.designed, laidOut: laidOut)
            guard let response = HTTPURLResponse(url: document.url, statusCode: Int(document.answer.status),
                                                 httpVersion: "HTTP/1.1", headerFields: fields) else {
                task.didFailWithError(URLError(.badServerResponse))
                return
            }
            task.didReceive(response)
            task.didReceive(Data(body.utf8))
            task.didFinish()
        }
        func webView(_ webView: WKWebView, stop task: any WKURLSchemeTask) {}
    }

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeUIView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.defaultWebpagePreferences.allowsContentJavaScript = false
        config.defaultWebpagePreferences.preferredContentMode = .mobile
        config.setURLSchemeHandler(context.coordinator, forURLScheme: FrameScheme.scheme)
        let web = FrameView(frame: .zero, configuration: config)
        web.navigationDelegate = context.coordinator
        let coordinator = context.coordinator
        web.resized = { [weak web] in if let web { coordinator.fit(web) } }
        web.load(URLRequest(url: url))
        return web
    }

    func updateUIView(_ view: WKWebView, context: Context) {}
}

func mobileProblem(_ error: Error) -> String { (error as? Problem)?.description ?? error.localizedDescription }
#endif
