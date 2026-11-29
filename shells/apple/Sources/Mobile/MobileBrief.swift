#if os(iOS)
import SwiftUI

/// Opening the brief and pulling to refresh only read stored mail. Writing a new narrative is a separate action.
struct MobileBrief: View {
    let core: Core
    let open: (MailCopy) -> Void
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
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
                        messages(digest.items)
                    } else if loading {
                        ProgressView("Reading saved mail…").frame(maxWidth: .infinity)
                    }
                }
                .frame(maxWidth: 700)
                .padding()
                .frame(maxWidth: .infinity)
            }
            .background(Color(uiColor: .systemGroupedBackground))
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
                    .font(.system(.largeTitle, design: .serif, weight: .semibold))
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
#endif
