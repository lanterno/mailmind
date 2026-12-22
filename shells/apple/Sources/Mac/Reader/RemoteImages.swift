import Foundation
import Observation

/// What became of a mail's remote images, which can tell a sender the mail was opened: it has none, they are held
/// back, a person asked to see this message's, or they said this sender's always show. The Mac's reader and the
/// iPhone's and iPad's say it the same way.
enum RemoteImages: Equatable {
    case none
    case held(Int)
    case shown
    case always

    /// `remote`: how many the mail has, as the server counts them with all held back.
    static func of(remote: Int, shown: Bool, always: Bool) -> RemoteImages {
        if remote <= 0 { return .none }
        if always { return .always }
        return shown ? .shown : .held(remote)
    }

    /// Of `opened`, as `shown` and `senders` have it now.
    @MainActor
    static func of(_ opened: API.MessageOpened, copy: MailCopy, shown: ShownImages, senders: ImageSenders)
        -> RemoteImages
    {
        let always = senders.always(opened)
        return of(remote: opened.blockedImages + opened.blockedCssUrls, shown: shown.contains(copy) || always,
                  always: always)
    }

    /// The frame's sandbox, and what became of the mail's remote images.
    var sandbox: String {
        switch self {
        case .none: String(localized: "Sandboxed")
        case .held(let blocked): String(localized: "Sandboxed · \(blocked) tracker\(blocked == 1 ? "" : "s") blocked")
        case .shown: String(localized: "Sandboxed · images shown")
        case .always: String(localized: "Sandboxed · this sender’s images always show")
        }
    }

    /// Whether the frame loads them.
    var load: Bool { self == .shown || self == .always }
}

/// The messages whose remote images a person asked to see, for as long as MailMind is open: what the reader's frame
/// loads them with, wherever the message shows (the pane, a conversation, its own window), and what File › Print puts
/// on paper, so a ticket's code prints as it shows.
@MainActor
@Observable
final class ShownImages {
    static let shared = ShownImages()
    /// The messages by their account and key, which each keeps wherever it is filed.
    private struct Message: Hashable {
        let account: String
        let key: Int
    }

    private var shown: Set<Message> = []

    func contains(_ copy: MailCopy) -> Bool { shown.contains(Message(account: copy.account, key: copy.key)) }

    func show(_ copy: MailCopy) { shown.insert(Message(account: copy.account, key: copy.key)) }
}

/// The senders whose remote images always show, once a person has said so (`/api/sender/images`). The server keeps
/// them, and says of each message it opens whether its sender is one (`images_allowed`). What a person says in this
/// run is kept here beside it, since a message opened before they said it carries the older answer. Settings lists
/// them all (`kept`), each with a way to let it go.
@MainActor
@Observable
final class ImageSenders {
    static let shared = ImageSenders()
    private var said: [String: Bool] = [:]
    /// Every sender the server keeps, in its order, as last read (`read`) and changed since: nil until it has been.
    private(set) var kept: [String]?

    /// An address as the list holds one, or nil for what isn't an address.
    static func key(_ address: String?) -> String? {
        let key = (address ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return key.contains("@") ? key : nil
    }

    /// The sender of `opened` a person may say it of, or nil: your own mail (a draft, or from one of `mine`) has no
    /// sender to say it of.
    static func rememberable(_ opened: API.MessageOpened, mine: Set<String>) -> String? {
        guard opened.isDraft != true, !SendGuard.isMine((opened.fromAddr ?? "").lowercased(), mine) else { return nil }
        return key(opened.fromAddr)
    }

    /// Whether `opened`'s sender's images always show: what was said in this run, else what the server said as it
    /// opened the message.
    func always(_ opened: API.MessageOpened) -> Bool {
        guard let key = Self.key(opened.fromAddr) else { return false }
        return said[key] ?? opened.imagesAllowed
    }

    /// Have the server keep `address` (or let it go), and hold its answer for the messages already open and the list
    /// Settings shows.
    func set(_ address: String, allow: Bool, routes: any OverLimitRoutes) async throws {
        let answer = try await routes.post(API.Post.SenderImages.self,
                                           API.SenderImagesBody(address: address, allow: allow))
        said[answer.address] = answer.allow
        if let key = Self.key(address) { said[key] = answer.allow }
        if var list = kept {
            list.removeAll { $0 == answer.address }
            if answer.allow { list.append(answer.address) }
            kept = list
        }
    }

    /// Read the senders the server keeps, as Settings opens.
    func read(routes: any RouteCaller) async throws {
        kept = try await routes.get(API.Get.SenderImages.self, [:]).senders
    }
}
