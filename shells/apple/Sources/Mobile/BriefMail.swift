import Foundation

/// The mail the iPhone's brief lists: what needs you, a conversation once, by its weightiest message, as the core lists
/// it; and with nothing that does, the newest conversations of every account's Inbox. Outside `#if os(iOS)`, so the
/// Mac's tests run it with no simulator.
struct BriefMail: Equatable {
    let needsYou: Bool
    let rows: [MessageRow]

    /// How many it lists.
    static let most = 12

    static func read(_ calls: any CoreCalls) async throws -> BriefMail {
        let needing = try await Lists.read(calls, .needsYou, first: most).rows
        guard needing.isEmpty else { return BriefMail(needsYou: true, rows: needing) }
        let newest = try await Lists.read(calls, .inboxes(grouped: true, only: nil), first: most).rows
        return BriefMail(needsYou: false, rows: newest)
    }
}
