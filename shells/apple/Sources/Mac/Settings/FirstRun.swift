#if os(macOS)
import AppKit
import SwiftUI

/// The first run keeps connecting mail and the optional AI setup together, with the provider's disclosure
/// visible before a person opens AI Settings.
struct Welcome: View {
    let status: AppStatus
    /// Whether the window's traffic lights stand over the scene's top left; a test's picture has none.
    var lights = true
    @State private var kept: Set<API.AiProvider>?
    @Environment(\.meadow) private var meadow
    @Environment(\.openSettings) private var openSettings

    init(status: AppStatus, kept: Set<API.AiProvider>? = nil, lights: Bool = true) {
        self.status = status
        self.lights = lights
        _kept = State(initialValue: kept)
    }

    private var provider: API.AiProvider { status.preferences?.aiProvider ?? .anthropic }
    /// AI mode, which a fresh home starts with off.
    private var aiMode: Bool { status.preferences?.aiEnabled ?? false }

    var body: some View {
        ScrollView {
            VStack(spacing: 0) {
                hero
                VStack(alignment: .leading, spacing: 14) {
                    WelcomeCard(icon: .inbox, title: String(localized: "Your mailbox"), text: Self.noAccounts) {
                        Button { status.addingFirstAccount = true } label: {
                            MeadowIconView(.plus, size: 15)
                            Text("Connect an account…")
                        }
                        .meadowButton(.primary)
                        .keyboardShortcut(.defaultAction)
                        SettingHelp(Self.readOnly)
                        Button {
                            status.settingsTab = .general
                            openSettings()
                        } label: {
                            MeadowIconView(.shield, size: 15)
                            Text("Read Only in Settings…")
                        }
                        .meadowButton(.quiet, small: true)
                    }
                    WelcomeCard(icon: .wind, title: String(localized: "Optional AI features"),
                                text: aiMode ? Self.aiOn : Self.aiOff) {
                        if aiMode, provider.needsKey {
                            AIKeyView(status: status, provider: provider, kept: $kept)
                        }
                        Button {
                            status.settingsTab = .ai
                            openSettings()
                        } label: {
                            MeadowIconView(.sliders, size: 15)
                            Text("Open AI Settings…")
                        }
                        .meadowButton(.ai)
                        SettingHelp(AIWords.sends(status.preferences, status.digest?.ai))
                    }
                }
                .padding(.top, -48)
                .frame(maxWidth: 800, alignment: .leading)
                .padding(.horizontal, 40)
                .padding(.bottom, 56)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .scrollContentBackground(.hidden)
        // The scene runs to the window's top, the traffic lights over its sky, as the mail window's sky does: the
        // window has no title bar of the system's (`WindowChrome`), so the scroll view keeps no room for one.
        .ignoresSafeArea(.container, edges: .top)
        .background {
            ZStack {
                meadow.paper
                MeadowGrain()
            }
            .ignoresSafeArea()
        }
    }

    static let noAccounts = String(localized: """
        Connect an account to read and write mail on this Mac. MailMind finds the settings for supported providers \
        and keeps the account password in your login Keychain.
        """)

    static let readOnly = String(localized: "To explore without changing mail on your server, turn on Read only in General.")

    private static let aiOff = String(localized: """
        Get a daily brief, ask questions about your inbox or draft a reply. AI is off. To enable it, choose a \
        provider or a model running on your Mac in AI Settings.
        """)

    private static let aiOn = String(localized: """
        AI is on for your daily brief, inbox questions and reply drafts. You can change the provider, set a spending \
        limit or turn AI off in Settings.
        """)

    /// The scene across the top (`.bhero`), from the window's top, with the greeting on its sky: said once, with no
    /// line over it. With the traffic lights over the scene's corner, the scene is their row higher (`row`): it spans
    /// the whole window, which crops more of its sky away the wider it is, and at the size the window opens at the
    /// sun or the moon still shows. The greeting stands just below the lights, its capitals about as far under them as
    /// they are under the window's top (`room`). A press on the sky moves the window, as the top bar's empty stretches
    /// do, for the welcome covers the top bar.
    private var hero: some View {
        let row: CGFloat = lights ? 36 : 0
        let room: CGFloat = lights ? 8 : 0
        return MeadowScene(seed: 11)
            .frame(height: 220 + row)
            .overlay { WindowDragArea() }
            .overlay(alignment: .topLeading) {
                Text("Welcome to MailMind.")
                    .font(.meadow(.display, 40, .bold))
                    .foregroundStyle(meadow.ink)
                    .accessibilityAddTraits(.isHeader)
                    .padding(.leading, 40)
                    .padding(.top, 32 + room)
            }
    }

}

private struct WelcomeCard<Action: View>: View {
    let icon: MeadowIcon
    let title: String
    let text: String
    @ViewBuilder let action: () -> Action
    @Environment(\.meadow) private var meadow

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 10) {
                MeadowIconView(icon, size: 20).foregroundStyle(meadow.ink2)
                Text(title)
                    .font(.meadow(.display, 22, .semibold))
                    .foregroundStyle(meadow.ink)
                    .accessibilityAddTraits(.isHeader)
            }
            Text(text)
                .font(.meadow(.ui, 15))
                .foregroundStyle(meadow.ink2)
                .lineSpacing(MeadowFace.ui.lineSpacing(size: 15, lineHeight: 1.45))
                .fixedSize(horizontal: false, vertical: true)
            action()
        }
        .padding(22)
        .frame(maxWidth: .infinity, alignment: .leading)
        .meadowPanel(radius: 16, raised: true)
        .accessibilityElement(children: .contain)
    }
}
#endif
