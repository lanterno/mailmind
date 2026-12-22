import Foundation

/// Opening a message marks it read on its own, as the page's `markOpenedRead` does, only once the digest has said
/// MailMind runs with its writes on. Read only would turn each one down with its 409, so nothing is asked, and the
/// row stays as the server has it; nor is anything asked before the profile is known.
@MainActor
enum MarksOpened {
    /// How long a message is read before it counts: running down a list leaves the rest unread (`DWELL_MS`).
    static let dwell = Duration.milliseconds(1200)

    /// Whether opening a message marks it read under `profile`, the digest's: nil until the digest has said.
    static func marks(_ profile: String?) -> Bool {
        guard let profile else { return false }
        return profile != "read-only"
    }

    /// Say `copy` was opened, which marks it read, where `profile` lets it: whether the core took it, so what shows it
    /// can say so. Nobody asked for the mark, so nothing is said where it isn't made, by the core or here.
    @discardableResult
    static func mark(_ copy: MailCopy, routes: any CoreCalls, profile: String?) async -> Bool {
        guard marks(profile) else { return false }
        return (try? await routes.run(.opened(rows: [copy.alone]))) != nil
    }
}
