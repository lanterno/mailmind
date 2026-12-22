#if os(macOS)
import Foundation

/// How the mailbox reads its lists: each as the core's view (`/api/view/*`), as the page holds every list
/// (`heldListOf` in data.ts); one message's row from what its folder lists; and a lane's search hits, a page of 200
/// at a time.
enum Lists {
    static let pageSize = 200

    /// The view a place's list is held as: one account's folder, or every account's Inbox, as one row a conversation
    /// when grouped, held to the Inbox's tab where it is an Inbox; a view that isn't a folder, of one account or every
    /// one; or a search, in every account or the one asked from as `scope` says (always that one for a
    /// conversation's). Nil for a place that isn't a list of mail (the Document Hub, a lane, the desk's screens).
    static func held(_ place: Place, grouped: Bool, scope: API.SearchScope, tab: InboxTab) -> API.OpenViewBody? {
        let only: API.ViewTab? = place.isInbox ? tab.only : nil
        switch place {
        case .allInboxes:
            return API.OpenViewBody(grouped: grouped, list: "inboxes", only: only)
        case .folder(let account, let folder):
            return API.OpenViewBody(account: account, folder: folder, grouped: grouped, list: "folder", only: only)
        case .virtual(let virtual, let account):
            return API.OpenViewBody(account: account, grouped: grouped, list: virtual.list)
        case .search(let search) where search.lane == nil:
            let held: API.SearchScope = search.thread != nil ? .account : search.account.isEmpty ? .all : scope
            return API.OpenViewBody(account: search.account, grouped: grouped, list: "search", q: search.q, scope: held,
                                    thread: search.thread)
        case .search, .documents, .desk:
            return nil
        }
    }

    /// Whether the list `body` names holds the copy open in the reader where it stands as it hears a change, though it no
    /// longer fits: the Inbox's tabs, and a search, whose `is:unread` would else let go of each message as it is read.
    static func holdsOpen(_ body: API.OpenViewBody) -> Bool {
        body.only != nil || body.list == "search"
    }

    /// The view `body` names, over `wire`: opened with the rows the list shows first and the copy a tab holds.
    static func view(_ wire: Wire, _ body: API.OpenViewBody) -> ListViewLink {
        ListViewLink(
            open: { first, count, keep in
                var body = body
                (body.first, body.count) = (first, count)
                if body.only != nil { body.keep = keep?.named }
                return try await wire.post(API.Post.ViewOpen.self, body)
            },
            visible: { view, first, count in
                try await wire.post(API.Post.ViewVisible.self, API.ViewShownBody(count: count, first: first, view: view)).batch
            },
            changed: { view, keep in
                try await wire.post(API.Post.ViewChanged.self,
                                    API.ViewChangedBody(keep: holdsOpen(body) ? keep?.named : nil, view: view))
            },
            close: { view in _ = try? await wire.post(API.Post.ViewClose.self, API.ViewBody(view: view)) })
    }

    /// The row a folder lists for one message, by its UID and, where it is known, its key, as the server reads it
    /// from what is stored (`/api/message/row`), however far down its folder: nil where the folder lists none of it.
    /// The row stands for that message alone. With no UID, the newest copy its key has in the folder: a move's Undo
    /// gives the copy it brings back a new one.
    static func row(_ wire: Wire, account: String, folder: String, uid: Int?, key: Int? = nil) async -> API.FolderRow? {
        guard uid != nil || key != nil,
              var row = try? await wire.get(API.Get.MessageRow.self, [
                  "account": account, "folder": folder, "uid": uid.map(String.init), "key": key.map(String.init),
              ]).row
        else { return nil }
        row.count = nil
        row.threadCount = nil
        return row
    }

    /// A search's hits as the server sends them: a lane reads their dates. A lane's leave out the Trash and Junk, as
    /// the server reads `lane`.
    static func hits(_ wire: Wire, _ search: Search, scope: API.SearchScope, offset: Int, limit: Int)
        async throws -> (hits: [API.SearchHit], hasMore: Bool)
    {
        let held: API.SearchScope = search.thread != nil ? .account : search.account.isEmpty ? .all : scope
        let read = try await wire.get(API.Get.Search.self, [
            "q": search.q, "scope": held.rawValue, "account": search.account, "thread": search.thread,
            "lane": search.lane?.rawValue, "limit": String(limit), "offset": String(offset),
        ])
        switch read {
        case .searchPage(let page): return (page.items, page.hasMore)
        case .nothingAsked(let none): return (none.items, none.hasMore)
        }
    }

}
#endif
