#if os(macOS)
import SwiftUI

/// Signing in to an account with its provider, in place of a password (the page's `SignIn`): the provider's page opens
/// in the person's browser, and its answer goes back to the core, never to the sheet, which asks how the sign-in stands
/// until it is over. The core saves the account once its mailbox has let the person in.
@MainActor
@Observable
final class AccountSignIn {
    enum Stands: Equatable {
        /// None is under way.
        case idle
        /// The provider's page is open in the browser.
        case waiting(page: URL)
        /// The browser came back, and the account is being tried and saved.
        case checking
        /// It ended, and no account was saved: why, and the page that helps.
        case failed(String, link: API.Link?)
    }

    private(set) var stands: Stands
    /// The one under way, by the core's name for it.
    private var id: String?

    static let askEvery: Duration = .seconds(1)

    init(stands: Stands = .idle) {
        self.stands = stands
    }

    /// An account a sign-in saved, and what a person is told of one that reads mail and can't send.
    struct Saved: Equatable {
        let but: Tested?
    }

    /// Sign in to `address` with `provider`, until it is over: nil where no account was saved (`stands` says why), and
    /// where it was stopped.
    func run(_ provider: API.SignInWith, to address: String, calls: any CoreCalls) async -> Saved? {
        id = nil
        stands = .idle
        var begun: API.SignInBegun?
        do {
            let new = try await calls.post(API.Post.AccountsSignIn.self, API.SignInBody(email: address, with: provider))
            begun = new
            id = new.id
            guard let page = URL(string: new.url) else {
                over(.failed(Self.unanswered, link: nil))
                return nil
            }
            stands = .waiting(page: page)
            AppSeams.links.open(page)
            while true {
                try await AppSeams.clock.sleep(for: Self.askEvery, ticking: true)
                guard id == new.id else { return nil }
                let now = try await calls.get(API.Get.AccountsSignIn.self, ["id": new.id])
                // Stopped while the core answered.
                guard id == new.id else { return nil }
                switch now.state {
                case .waiting: break
                case .checking: stands = .checking
                case .failed:
                    over(.failed(now.says ?? Self.unanswered, link: now.link))
                    return nil
                case .done:
                    over(.idle)
                    return Saved(but: now.says.map { .failed($0, link: now.link) })
                }
            }
        } catch {
            guard id == begun?.id else { return nil }
            over(.failed((error as? Problem)?.detail ?? Self.unanswered, link: nil))
            return nil
        }
    }

    /// Give up the one under way, so nothing is saved that the person went away from.
    func stop(calls: (any CoreCalls)?) {
        guard let id else { return }
        over(.idle)
        Task { _ = try? await calls?.post(API.Post.AccountsSignInEnd.self, API.SignInNamed(id: id)) }
    }

    private func over(_ stands: Stands) {
        id = nil
        self.stands = stands
    }

    static let unanswered = String(localized: "The sign-in didn’t finish. Try again.")
}

/// The account sheet's Sign-in row: the button that opens the provider's page, and how the sign-in stands.
struct SignInRow: View {
    let signIn: AccountSignIn
    let provider: API.SignInWith
    /// The account is there, and is signed in to again.
    let again: Bool
    /// The page that helps before any trouble; a sign-in that failed may name another.
    let help: API.Link?
    let begin: () -> Void
    let stop: () -> Void
    @Environment(\.meadow) private var meadow

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            switch signIn.stands {
            case .idle:
                button(help: help)
            case .waiting(let page):
                underWay(String(localized: "Sign in on \(provider.label)’s page in your browser, then come back here."))
                HStack(spacing: 8) {
                    Button("Open the Page Again") { AppSeams.links.open(page) }
                        .meadowButton(small: true)
                    Button("Stop", action: stop)
                        .meadowButton(small: true)
                }
            case .checking:
                underWay(String(localized: "Checking that your mail opens…"))
            case .failed(let why, let link):
                button(help: link == nil ? help : nil)
                TestedWords(tested: .failed(why, link: link))
            }
        }
    }

    @ViewBuilder private func button(help: API.Link?) -> some View {
        if again {
            SettingHelp(String(localized: "Signed in with \(provider.label). If it stops working, sign in again."))
        }
        HStack(spacing: 8) {
            if again {
                Button("Sign In Again", action: begin)
                    .meadowButton(small: true)
            } else {
                Button("Sign In with \(provider.label)", action: begin)
                    .meadowButton(.primary)
                    .keyboardShortcut(.defaultAction)
            }
            if let help { LinkButton(link: help) }
        }
    }

    private func underWay(_ words: String) -> some View {
        HStack(spacing: 6) {
            ProgressView().controlSize(.small)
            Text(words).fixedSize(horizontal: false, vertical: true)
        }
        .font(.meadow(.ui, 13, .semibold))
        .foregroundStyle(meadow.ink3)
    }
}
#endif
