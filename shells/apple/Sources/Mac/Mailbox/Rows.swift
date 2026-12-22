import Foundation

/// A list's row (`mm_app::MessageRow`) as the window reads it: the core says who sent it, when and what it asks of the
/// person, and the window only lays that out.
extension MessageRow {
    /// A message no list holds, by its copy, with what its head (`/api/message/body`) and its conversation's member
    /// (`/api/thread`) say of it. It stands for itself, never a whole conversation. Where neither says, it reads as
    /// read and not starred, as the page's reader takes a message it has no row for.
    init(_ copy: MailCopy, head: API.MessageOpened?, member: API.ThreadMessage?) {
        let name = member?.fromName ?? head?.fromName ?? "", address = member?.fromAddr ?? head?.fromAddr ?? ""
        self.init(key: MessageKey(copy.key), account: copy.account, folder: copy.folder, uid: Int64(copy.uid),
                  sender: name.isEmpty ? address : name, senderAddress: address,
                  sentTo: (member?.sentTo ?? []).map { Addressee(name: $0.name, address: $0.addr) },
                  sentToMore: UInt32(clamping: member?.sentToMore ?? 0), subject: member?.subject ?? head?.subject ?? "",
                  snippet: member?.snippet ?? "", date: 0, when: member?.when ?? "", unread: !(member?.seen ?? true),
                  flagged: member?.flagged ?? false,
                  attachment: member?.hasAttach ?? !(head?.attachments.isEmpty ?? true), junk: member?.isJunk ?? false,
                  thread: head?.threadId ?? "", count: 1, threadCount: 1, whole: false, needsYou: false,
                  replyWorthy: false, action: "", summary: "", bucket: nil)
    }

    /// The sender's name, where they wrote one: `sender` is their address where they didn't.
    var senderName: String? { sender.isEmpty || sender == senderAddress ? nil : sender }

    /// The number the row shows beside its sender: how many its conversation holds, where it stands for more than one.
    var conversationCount: Int? { count > 1 && threadCount > 1 ? Int(threadCount) : nil }

    /// The junk tag's word: the bucket's first part, or "junk".
    var junkTag: String? {
        guard junk else { return nil }
        let bucket = bucket.flatMap { $0.isEmpty ? nil : $0 } ?? "junk"
        return String(bucket.split(separator: "/").first ?? "junk")
    }

    /// The line under the subject: the AI's summary when there is one, else the snippet.
    var gist: String { summary.isEmpty ? snippet : summary }
}

/// A row's words and marks from its fields, as the page's row says them.
@MainActor
enum RowWords {
    /// Whom a row names, and whose avatar stands beside it.
    struct Who: Equatable {
        let name: String
        let avatarName: String?
        let avatarAddress: String?

        /// What the avatar's colour goes by: the name, else the address, as a sender's does (`MessageRow.sender`).
        var avatarKey: String { [avatarName, avatarAddress].compactMap { $0 }.first { !$0.isEmpty } ?? "" }
    }

    /// For mail from one of your own addresses, the people it went to ("To Ada", "To Ada, Lin +2"), each by first
    /// name or an organisation whole (`Words.calling`), else by address, and the first of them in the avatar; else
    /// who sent it. Your own that went to no one else is named by who wrote it, as the reader names it
    /// (`MessageWords.otherSide`), as the page's `whoOf` does.
    static func who(fromName: String?, fromAddr: String?, sentTo: [Addressee], sentToMore: Int, mine: Set<String>) -> Who {
        let sender = Who(name: [fromName, fromAddr].compactMap { $0 }.first { !$0.isEmpty } ?? "",
                         avatarName: fromName, avatarAddress: fromAddr)
        guard let from = fromAddr, SendGuard.isMine(from.lowercased(), mine) else { return sender }
        let others = sentTo.filter { !SendGuard.isMine($0.address.lowercased(), mine) }
        guard let first = others.first else { return sender }
        let names = others.map { Words.calling($0.name, address: $0.address) ?? $0.address }.joined(separator: ", ")
        let more = sentToMore > 0 ? " +\(sentToMore)" : ""
        return Who(name: String(localized: "To \(names)\(more)"), avatarName: first.name, avatarAddress: first.address)
    }

    static func who(_ row: MessageRow, mine: Set<String>) -> Who {
        who(fromName: row.senderName, fromAddr: row.senderAddress.isEmpty ? nil : row.senderAddress, sentTo: row.sentTo,
            sentToMore: Int(row.sentToMore), mine: mine)
    }

    static func who(_ item: API.DigestItem, mine: Set<String>) -> Who {
        who(fromName: item.fromName, fromAddr: item.fromAddr,
            sentTo: item.sentTo.map { Addressee(name: $0.name, address: $0.addr) }, sentToMore: item.sentToMore,
            mine: mine)
    }

    /// The name a brief gives a message it lists: whom its row names, or a dash where that is no one.
    static func named(_ item: API.DigestItem, mine: Set<String>) -> String { orDash(who(item, mine: mine)) }
    static func named(_ row: MessageRow, mine: Set<String>) -> String { orDash(who(row, mine: mine)) }

    private static func orDash(_ who: Who) -> String { who.name.isEmpty ? "—" : who.name }
}

/// A sender's monogram as the page draws it (lib/text.ts): two initials and a hue the address always gets.
enum Monogram {
    /// A hue from the whole wheel (`avatarHue`), in degrees.
    static func hue(_ text: String?) -> Int {
        var hue = 0
        for unit in (text ?? "").utf16 { hue = (hue * 31 + Int(unit)) % 360 }
        return hue
    }

    /// Two initials (`initialsOf`): the capitalised words of the name, or its words, or the address's first letter.
    static func initials(name: String?, address: String?) -> String {
        let name = name ?? ""
        // A Character holds its combining marks, so a run of letters is a word.
        let words = name.contains("@") ? [] : name.split(whereSeparator: { !$0.isLetter }).map(String.init)
        let capitals = words.filter { $0.first.map { String($0) != String($0).lowercased() } ?? false }
        let chosen = capitals.count >= 2 ? capitals : words
        if !chosen.isEmpty {
            return chosen.prefix(2).compactMap { $0.first.map(String.init) }.joined().uppercased()
        }
        let source = address.flatMap { $0.isEmpty ? nil : $0 } ?? name
        return source.first { $0.isLetter || $0.isNumber }.map { String($0).uppercased() } ?? "?"
    }
}
