import Foundation

/// How the mailbox reads its lists: each held as the core's view (`MailListModel`), as the page holds every list
/// (`heldListOf` in data.ts); one message's row from what its folder lists; and a list read once, for what shows some
/// of its rows as something other than a list (a lane, a card).
enum Lists {
    /// How many rows a lane reads at a time.
    static let pageSize = 200

    /// The list a place shows: one account's folder, or every account's Inbox, as one row a conversation when grouped,
    /// held to `tab` where it is an Inbox and the window has the Inbox's tabs; a view that isn't a folder, of one
    /// account or every one; or a search, in every account or the one asked from as `scope` says (always that one for a
    /// conversation's), a lane's leaving out the Trash and Junk. Nil for a place that isn't a list of mail (the
    /// Document Hub, the desk's screens).
    static func held(_ place: Place, grouped: Bool, scope: API.SearchScope, tab: InboxTab?) -> MailList? {
        let only = place.isInbox ? tab?.only : nil
        switch place {
        case .allInboxes:
            return .inboxes(grouped: grouped, only: only)
        case .folder(let account, let folder):
            return .folder(account: account, folder: folder, grouped: grouped, only: only)
        case .virtual(let virtual, let account):
            return virtual.list(of: account)
        case .search(let search):
            let one = !search.account.isEmpty && (search.thread != nil || scope == .account)
            return .search(q: search.q, account: one ? search.account : nil, thread: search.thread,
                           lane: search.lane != nil)
        case .documents, .desk:
            return nil
        }
    }

    /// The row a folder lists for one message, by its UID and, where it is known, its key, as the core reads it from
    /// what is stored, however far down its folder: nil where the folder lists none of it. The row stands for that
    /// message alone. With no UID, the newest copy its key has in the folder: a move's Undo gives the copy it brings
    /// back a new one.
    static func row(_ calls: any CoreCalls, account: String, folder: String, uid: Int?, key: Int? = nil) async
        -> MessageRow?
    {
        guard uid != nil || key != nil else { return nil }
        return try? await calls.findRow(account: account, folder: folder, uid: uid, key: key)
    }

    /// The first `count` rows of a list as it stands now, how many it holds, and what it leaves out: its view is
    /// opened, read and let go.
    static func read(_ calls: any CoreCalls, _ list: MailList, first count: Int) async throws
        -> (rows: [MessageRow], total: Int, leavesOut: LeftOut)
    {
        let opened = try await calls.openList(list, keep: nil, shown: .rows(0, min(count, MailListModel.mostShown)))
        do {
            var rows = opened.batch.ranges.flatMap(\.rows)
            let total = Int(opened.batch.total)
            // Each window down sends only the rows past those it has sent, in the order the view took as it opened.
            while rows.count < min(count, total) {
                let lacking = min(count - rows.count, MailListModel.mostShown)
                let next = try await calls.showRows(opened.view, .rows(rows.count, lacking))
                let sent = next.batch?.ranges.flatMap(\.rows) ?? []
                guard !sent.isEmpty else { break }
                rows += sent
            }
            await calls.closeView(opened.view)
            return (Array(rows.prefix(count)), total, opened.leavesOut)
        } catch {
            await calls.closeView(opened.view)
            throw error
        }
    }
}
