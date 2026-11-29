#if os(iOS)
import SwiftUI

struct MobileAISettings: View {
    let core: Core
    @Environment(\.dismiss) private var dismiss
    @State private var original: API.Preferences?
    @State private var enabled = false
    @State private var provider: API.AiProvider = .anthropic
    @State private var model = ""
    @State private var url = ""
    @State private var key = ""
    @State private var kept: Set<API.AiProvider> = []
    @State private var loading = false
    @State private var saving = false
    @State private var problem: String?

    var body: some View {
        NavigationStack {
            Form {
                if original != nil {
                    Section {
                        Toggle("Use AI for mail", isOn: $enabled)
                    } footer: {
                        Text("With AI on, the selected provider automatically receives senders, subjects and opening text from the last 30 days of inbox mail and new messages as they arrive. It uses those summaries to write briefs. Attachments stay on this device.")
                    }
                    if enabled {
                        Section {
                            Picker("AI provider", selection: $provider) {
                                ForEach(API.AiProvider.allCases, id: \.self) { item in
                                    Text(item.mobileName).tag(item)
                                }
                            }
                            .onChange(of: provider) { _, choice in
                                key = ""
                                model = original?.aiProvider == choice ? original?.aiModel ?? "" : ""
                                url = original?.aiProvider == choice ? original?.aiBaseUrl ?? "" : ""
                            }
                            if provider == .compatible || provider == .local {
                                TextField("Server URL", text: $url, prompt: Text(provider == .local ? "http://127.0.0.1:11434/v1" : "https://…/v1"))
                                    .keyboardType(.URL).textInputAutocapitalization(.never).autocorrectionDisabled()
                                TextField("Model name", text: $model)
                                    .textInputAutocapitalization(.never).autocorrectionDisabled()
                            }
                        } header: {
                            Text("Provider")
                        } footer: {
                            if provider == .local {
                                Text("Start a separate model server on this device and enter its model name. The local URL must use localhost, 127.0.0.1 or [::1].")
                            } else if provider == .compatible {
                                Text("Enter the API base URL and model name for a service compatible with OpenAI chat completions. A server on another device requires HTTPS.")
                            }
                        }
                        Section {
                            SecureField(kept.contains(provider) ? "Replace saved API key" : "API key", text: $key)
                                .textInputAutocapitalization(.never)
                                .autocorrectionDisabled()
                                .privacySensitive()
                        } header: {
                            Text("Credential")
                        } footer: {
                            Text(keyNote)
                        }
                        if original?.draftAhead == true {
                            Text("Draft replies ahead is enabled. Your provider also receives important conversations to prepare replies.")
                        }
                        if original?.weeklyReview == true {
                            Text("Weekly review is enabled. Your provider also receives waiting threads’ subjects and recipients and meeting names.")
                        }
                    }
                } else if loading {
                    ProgressView("Loading settings…")
                }
                if let problem {
                    Section {
                        Text(problem).foregroundStyle(.red)
                        if original == nil { Button("Try again") { Task { await load() } } }
                    }
                }
            }
            .navigationTitle("AI settings")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }.disabled(saving)
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") { Task { await save() } }
                        .disabled(!canSave || saving)
                }
            }
            .disabled(saving)
            .interactiveDismissDisabled(saving)
            .task { await load() }
        }
    }

    private var keyNote: String {
        if kept.contains(provider) { return String(localized: "A key is saved in this device’s Keychain. Leave the field empty to keep it.") }
        if provider == .local || provider == .compatible { return String(localized: "Enter a key if your model server requires one.") }
        if provider == .gemini { return String(localized: "Use a key from a Google project with billing enabled. Google may use free-tier requests, including mail, to improve its products.") }
        return String(localized: "Your key is saved in this device’s Keychain. Your provider bills API usage separately from subscriptions.")
    }

    private var canSave: Bool {
        guard original != nil else { return false }
        guard enabled else { return true }
        if provider == .local || provider == .compatible {
            return !model.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                && (provider == .local || !url.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }
        return kept.contains(provider) || !key.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    private func load() async {
        guard !loading, original == nil else { return }
        loading = true
        defer { loading = false }
        problem = nil
        do {
            let prefs = try await core.get(API.Get.Preferences.self).preferences
            kept = Set(try await core.get(API.Get.AiKey.self).kept)
            enabled = prefs.aiEnabled
            provider = prefs.aiProvider
            model = prefs.aiModel
            url = prefs.aiBaseUrl
            original = prefs
        } catch { problem = "Couldn’t read AI settings." }
    }

    private func save() async {
        guard canSave, !saving, let original else { return }
        saving = true
        defer { saving = false }
        problem = nil
        var storedKey = false
        do {
            if enabled && !key.isEmpty {
                let body = API.KeyBody(key: key, provider: provider)
                key = ""
                kept = Set(try await SecretPost.post(core, API.Post.AiKey.self, body).kept)
                storedKey = true
            }
            var change = API.ChangedPreferences(aiEnabled: enabled)
            if enabled {
                if provider != original.aiProvider { change.aiProvider = provider }
                if model != original.aiModel || change.aiProvider != nil { change.aiModel = model.trimmingCharacters(in: .whitespacesAndNewlines) }
                if url != original.aiBaseUrl || change.aiProvider != nil { change.aiBaseUrl = url.trimmingCharacters(in: .whitespacesAndNewlines) }
            }
            _ = try await core.post(API.Post.Preferences.self, change)
            dismiss()
        } catch {
            let reason = (error as? Problem)?.detail ?? String(localized: "Couldn’t save AI settings.")
            problem = storedKey ? String(localized: "Your key was saved. \(reason)") : reason
        }
    }
}

private extension API.AiProvider {
    var mobileName: String {
        switch self {
        case .anthropic: "Claude"
        case .openai: "OpenAI"
        case .gemini: "Gemini"
        case .local: String(localized: "Local model server")
        case .compatible: String(localized: "Compatible AI service")
        }
    }
}
#endif
