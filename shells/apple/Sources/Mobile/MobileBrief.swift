#if os(iOS)
import SwiftUI

/// Opening the brief and pulling to refresh only read stored mail. Writing a new narrative is a separate action.
struct MobileBrief: View {
    let core: Core
    let open: (MailCopy) -> Void
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var upcoming: [API.UpcomingEvent] = []
    @State private var digest: API.Digest?
    @State private var brief: API.Brief?
    @State private var loading = false
    @State private var writing = false
    @State private var problem: String?
    @State private var settings = false
    @State private var teaching = false

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    header
                    if let problem {
                        VStack(alignment: .leading, spacing: 8) {
                            Label(problem, systemImage: "exclamationmark.circle")
                            Button("Reload saved mail") { Task { await load() } }
                        }
                        .font(.subheadline)
                    }
                    if let digest {
                        narrative(digest.ai)
                        VStack(spacing: 0) {
                            if digest.ai.off == nil && digest.ai.engine != "none" {
                                tool("Ask your mail", icon: "sparkle.magnifyingglass") { MobileAsk(core: core, open: open) }
                                Divider()
                            }
                            tool("Your tasks", icon: "checklist") { MobileDesk(core: core, page: .tasks, open: open) }
                            if digest.ai.off == nil && digest.ai.engine != "none" {
                                Divider()
                                tool("Weekly review", icon: "calendar") { MobileDesk(core: core, page: .review, open: open) }
                                Divider()
                                tool("Plan a bulk action", icon: "square.stack.3d.up") { MobileDesk(core: core, page: .plan, open: open) }
                            }
                        }
                        .padding(.horizontal, 16)
                        .background(.background, in: RoundedRectangle(cornerRadius: 18))
                        if !upcoming.isEmpty {
                            VStack(alignment: .leading, spacing: 12) {
                                Text("Upcoming").font(.title3.weight(.semibold))
                                ForEach(Array(upcoming.enumerated()), id: \.offset) { _, event in
                                    Button {
                                        open(.named(key: event.key, folder: event.folder, uid: event.uid, account: event.account))
                                    } label: {
                                        VStack(alignment: .leading, spacing: 4) {
                                            Text(event.summary).font(.headline)
                                            Text(EventWhen.long(start: event.start, allDay: event.allDay)).font(.subheadline)
                                        }
                                    }
                                }
                            }
                        }
                        messages(digest.items)
                    } else if loading {
                        ProgressView("Reading saved mail…").frame(maxWidth: .infinity)
                    }
                }
                .frame(maxWidth: 700)
                .padding()
                .frame(maxWidth: .infinity)
            }
            .background(scheme == .dark ? Color.black : Color(uiColor: .systemGroupedBackground))
            .navigationTitle("Today’s brief")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button("AI settings", systemImage: "slider.horizontal.3") { settings = true }
                }
            }
            .refreshable { await load() }
            .task { await load() }
            .sheet(isPresented: $settings, onDismiss: { Task { await load() } }) {
                MobileAISettings(core: core)
            }
        }
    }

    private func tool<Destination: View>(_ name: LocalizedStringKey, icon: String,
                                          @ViewBuilder destination: () -> Destination) -> some View {
        NavigationLink(destination: destination()) {
            HStack {
                Image(systemName: icon).foregroundStyle(.tint).frame(width: 24)
                Text(name).font(.body.weight(.medium))
                Spacer()
                Image(systemName: "chevron.forward").font(.caption.bold()).foregroundStyle(.tertiary)
            }
            .frame(minHeight: 48).contentShape(Rectangle())
        }.buttonStyle(.plain)
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 0) {
            MeadowScene(seed: 21, alignment: .bottom)
                .meadowLight(scheme == .dark ? .night : .day)
                .frame(height: 100)
                .clipped()
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 5) {
                Text(Date.now, format: .dateTime.weekday(.wide).month(.wide).day())
                    .font(.subheadline.weight(.semibold)).foregroundStyle(.secondary)
                Text("Your day in mail")
                    .font(.system(.largeTitle, design: .default, weight: .semibold))
                    .tracking(-0.6)
                    .accessibilityAddTraits(.isHeader)
            }
            .padding()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.background, in: RoundedRectangle(cornerRadius: 20))
        .clipShape(RoundedRectangle(cornerRadius: 20))
    }

    private func narrative(_ ai: API.AiStatus) -> some View {
        let ready = ai.off == nil && ai.engine != "none"
        return VStack(alignment: .leading, spacing: 13) {
            HStack {
                Label("AI briefing", systemImage: "sparkles")
                    .font(.headline)
                    .accessibilityAddTraits(.isHeader)
                Spacer()
                Button {
                    withAnimation(reduceMotion ? nil : .easeInOut(duration: 0.18)) { teaching.toggle() }
                } label: { Image(systemName: "questionmark.circle") }
                    .accessibilityLabel("How AI briefing works")
                    .accessibilityValue(teaching ? "Expanded" : "Collapsed")
                    .frame(minWidth: 44, minHeight: 44)
            }
            if teaching {
                Text("Opening this page reads the brief already saved on your device. Writing a brief asks your AI provider to bring together the senders, subjects and summaries from your inbox.")
                    .font(.subheadline).foregroundStyle(.secondary)
            }
            if let brief, !brief.narrative.isEmpty {
                Text(brief.narrative).font(.body).lineSpacing(3).textSelection(.enabled)
                if brief.stale {
                    Label("Mail has changed since this brief was written.", systemImage: "clock")
                        .font(.footnote).foregroundStyle(.secondary)
                }
            } else {
                Text(ready ? "Write a short overview from the messages in your inbox." : "Connect an AI provider to turn your inbox summaries into a daily brief.")
                    .foregroundStyle(.secondary)
            }
            if ready {
                Button { Task { await write() } } label: {
                    if writing { ProgressView().accessibilityLabel("Writing brief") }
                    else { Label(brief?.narrative.isEmpty == false ? "Write again" : "Write brief", systemImage: "sparkles") }
                }
                .buttonStyle(.borderedProminent)
                .disabled(writing || loading || digest?.accounts.isEmpty != false)
            } else {
                Button("Configure AI") { settings = true }.buttonStyle(.bordered)
            }
        }
        .padding(.horizontal, 17).padding(.bottom, 17).padding(.top, 5)
        .background(.background, in: RoundedRectangle(cornerRadius: 18))
    }

    private func messages(_ items: [API.DigestItem]) -> some View {
        let needs = items.filter(\.needsYou)
        let shown = needs.isEmpty ? items : needs
        return VStack(alignment: .leading, spacing: 10) {
            Text(needs.isEmpty ? "Recent mail" : "Needs your attention")
                .font(.title3.weight(.semibold))
                .accessibilityAddTraits(.isHeader)
            if shown.isEmpty {
                Text("Your messages will appear here after an account syncs.")
                    .font(.subheadline).foregroundStyle(.secondary)
            } else {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(Array(shown.prefix(12).enumerated()), id: \.element) { index, item in
                        if index > 0 { Divider().padding(.leading, 16) }
                        Button {
                            open(MailCopy(key: item.key, folder: item.folder, uid: item.uid, account: item.account))
                        } label: {
                            HStack(spacing: 12) {
                                VStack(alignment: .leading, spacing: 5) {
                                    Text(item.fromName ?? item.fromAddr ?? item.account)
                                        .font(.subheadline.weight(.semibold)).foregroundStyle(.secondary)
                                    Text(item.subject.isEmpty ? String(localized: "(no subject)") : item.subject)
                                        .font(.headline).foregroundStyle(.primary).lineLimit(2)
                                    if !item.action.isEmpty {
                                        Text(item.action).font(.subheadline).foregroundStyle(.secondary).lineLimit(2)
                                    }
                                }
                                Spacer(minLength: 6)
                                Image(systemName: "chevron.forward").font(.caption).foregroundStyle(.tertiary)
                            }
                            .padding(16).contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                    }
                }
                .background(.background, in: RoundedRectangle(cornerRadius: 18))
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func load() async {
        guard !loading, !writing else { return }
        loading = true
        defer { loading = false }
        problem = nil
        do {
            digest = try await core.get(API.Get.Digest.self)
            upcoming = (try? await core.get(API.Get.Upcoming.self).items) ?? []
            switch try await core.get(API.Get.Briefing.self) {
            case .brief(let saved): brief = saved
            case .briefMissing: brief = nil
            }
        } catch { problem = "Couldn’t read the saved briefing." }
    }

    private func write() async {
        guard !writing, !loading else { return }
        writing = true
        defer { writing = false }
        problem = nil
        do {
            brief = brief == nil
                ? try await core.post(API.Post.Briefing.self, API.NoBody())
                : try await core.post(API.Post.BriefingRefresh.self, API.NoBody())
            if brief?.narrative.isEmpty != false {
                problem = "There are no inbox summaries to write from yet."
            }
        } catch let error as Problem {
            problem = error.detail ?? "Your provider couldn’t write the brief."
        } catch { problem = "Couldn’t write the brief. Try again." }
    }
}

private struct MobileAsk: View {
    let open: (MailCopy) -> Void
    @State private var model: AskModel
    @State private var question = ""

    init(core: Core, open: @escaping (MailCopy) -> Void) {
        self.open = open
        _model = State(initialValue: AskModel(link: CoreLink(core)))
    }

    var body: some View {
        List {
            Section {
                TextField("Ask about your mail", text: $question, axis: .vertical)
                Button("Ask", systemImage: "sparkles") { Task { await model.ask(question) } }
                    .disabled(question.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            } footer: { Text("Your AI provider receives excerpts from matching mail. Open a source to read the original.") }
            switch model.asking {
            case .reading: ProgressView("Reading your mail")
            case .failed(_, let why): Text(why)
            case .answered(_, let answer):
                Section("Answer") { Text(answer.answer).textSelection(.enabled) }
                Section("Sources") {
                    ForEach(Array(answer.sources.enumerated()), id: \.offset) { _, source in
                        Button(source.subject) { open(.named(key: source.key, folder: source.folder, uid: source.uid, account: source.account)) }
                    }
                }
            case nil: EmptyView()
            }
        }.navigationTitle("Ask your mail")
    }
}

private struct MobileDesk: View {
    enum Page: String { case tasks = "Your tasks", review = "Weekly review", plan = "Plan a bulk action" }
    let page: Page
    let open: (MailCopy) -> Void
    @State private var tasks: TasksModel
    @State private var review: ReviewModel
    @State private var plan: PlanModel
    @State private var command = ""
    @State private var applying = false

    init(core: Core, page: Page, open: @escaping (MailCopy) -> Void) {
        self.page = page
        self.open = open
        let link = CoreLink(core), notices = DeskNotices()
        _tasks = State(initialValue: TasksModel(link: link, notices: notices))
        _review = State(initialValue: ReviewModel(link: link))
        _plan = State(initialValue: PlanModel(link: link, notices: notices))
    }

    var body: some View {
        List {
            switch page {
            case .tasks:
                if tasks.tasks.isEmpty { Text("No saved tasks") }
                ForEach(tasks.tasks, id: \.id) { task in
                    VStack(alignment: .leading) {
                        Button { Task { await tasks.mark(task, done: !task.done) } } label: {
                            Label(task.title, systemImage: task.done ? "checkmark.circle.fill" : "circle")
                        }
                        if let copy = TasksModel.copy(of: task) { Button("Open source message") { open(copy) } }
                    }.buttonStyle(.borderless)
                    .swipeActions(allowsFullSwipe: false) {
                        Button("Delete task", role: .destructive) { Task { await tasks.remove(task) } }
                    }
                }
            case .review:
                switch review.stage {
                case .reading: ProgressView("Reading your week")
                case .written(let result):
                    Text(result.narrative).textSelection(.enabled)
                    ForEach(Array(result.next.enumerated()), id: \.offset) { Text($0.element) }
                    if !result.needs.isEmpty {
                        Section("Needs a reply") {
                            ForEach(Array(result.needs.enumerated()), id: \.offset) { _, item in
                                reviewSource(item.subject, account: item.account, folder: item.folder, key: item.key, uid: item.uid)
                            }
                        }
                    }
                    if !result.waiting.isEmpty {
                        Section("Waiting for replies") {
                            ForEach(Array(result.waiting.enumerated()), id: \.offset) { _, item in
                                reviewSource(item.subject, account: item.account, folder: item.folder, key: item.key, uid: item.uid)
                            }
                        }
                    }
                    if !result.meetings.isEmpty {
                        Section("Meetings") {
                            ForEach(Array(result.meetings.enumerated()), id: \.offset) { _, item in
                                reviewSource(item.summary, account: item.account, folder: item.folder, key: item.key, uid: item.uid)
                            }
                        }
                    }
                    Button("Write again") { Task { await review.again() } }
                case .failed(let why): Text(why)
                case .limit: Text("Daily AI limit reached")
                case .aiOff: Text("Enable AI in settings")
                case nil:
                    Text("Open your saved review. If this is your first review, your AI provider will write it using this week’s mail.")
                    Button("Open weekly review") { Task { await review.open() } }
                }
            case .plan:
                DisclosureGroup("How bulk actions work") {
                    GuideInstructions(guide: .plan).font(.callout)
                }
                TextField("Describe the messages and action", text: $command, axis: .vertical)
                    .onChange(of: command) { plan.stop() }
                Button("Preview action") { Task { await plan.plan(command) } }.disabled(command.isEmpty)
                switch plan.doing {
                case .planning: ProgressView()
                case .failed(_, let why): Text(why)
                case .noFilter: Text("Try a more specific request.")
                case .search(_, let filter): Text("Search filter: " + filter).textSelection(.enabled)
                case .plan(_, let preview, let armed):
                    Section(preview.filter) {
                        Text("\(preview.count) matching messages")
                        ForEach(Array(preview.sample.enumerated()), id: \.offset) { Text($0.element.subject) }
                        Button((armed ? "Confirm " : "") + PlanModel.label(preview.verb)) {
                            Task { applying = true; defer { applying = false }; await plan.press() }
                        }.disabled(applying || preview.count == 0)
                    }
                default: EmptyView()
                }
            }
            if let notice = tasks.notices.shown { Text(notice.text) }
        }.navigationTitle(page.rawValue).task { if page == .tasks { await tasks.load() } }
    }
    @ViewBuilder private func reviewSource(_ name: String, account: String, folder: String?, key: Int?, uid: Int?) -> some View {
        if let key, let folder, let uid {
            Button(name) { open(.named(key: key, folder: folder, uid: uid, account: account)) }
        } else {
            Text(name)
        }
    }

}
#endif
