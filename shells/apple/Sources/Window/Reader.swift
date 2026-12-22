import Foundation
import Observation

/// The message the reader shows: its headers from the route the page opens a body with (`/api/message/body`), and the
/// URL of its frame's document (`/api/message/body.html`), which the frame loads through the core on its own.
@MainActor
@Observable
final class ReaderModel {
    enum Stage: Equatable {
        case empty
        case loading(MailCopy)
        case open(MailCopy, API.MessageOpened)
        case failed(MailCopy, String)
    }

    private(set) var stage = Stage.empty
    @ObservationIgnored var core: Core?
    @ObservationIgnored private var opening: Task<Void, Never>?

    /// Open `copy`, or show nothing.
    func open(_ copy: MailCopy?) {
        opening?.cancel()
        guard let copy, let core else {
            stage = .empty
            return
        }
        stage = .loading(copy)
        opening = read(copy, from: core)
    }

    /// What is open goes by `copy` now, another message of its conversation: that one's headers are read, and what is
    /// open stays until they have come.
    func goOn(as copy: MailCopy) {
        guard let core, case .open = stage else { return open(copy) }
        opening?.cancel()
        opening = read(copy, from: core, keeping: true)
    }

    /// Read the headers of `copy` and show it, or say why it can't be, unless what is open is kept then (`keeping`).
    private func read(_ copy: MailCopy, from core: Core, keeping: Bool = false) -> Task<Void, Never> {
        Task { [weak self] in
            let query: KeyValuePairs<String, String?> = ["key": String(copy.key), "folder": copy.folder, "uid": String(copy.uid)]
            let read: Stage
            do {
                switch try await core.get(API.Get.MessageBody.self, query) {
                case .messageOpened(let opened): read = .open(copy, opened)
                case .prefetched: read = .failed(copy, String(localized: "This message couldn't be opened."))
                }
            } catch {
                read = .failed(copy, (error as? Problem)?.description ?? String(localized: "This message couldn't be opened."))
            }
            guard !Task.isCancelled else { return }
            if keeping, case .failed = read { return }
            self?.stage = read
        }
    }

    /// The head of `copy` as it opened, while the reader shows it.
    func opened(_ copy: MailCopy) -> API.MessageOpened? {
        if case .open(let shown, let opened) = stage, shown == copy { return opened }
        return nil
    }

    /// The head of `copy` once the reader has it: at once while it shows it, once the core has answered while it is
    /// opening it (a verb pressed before the body came waits for it), else none.
    func head(of copy: MailCopy) async -> API.MessageOpened? {
        if case .loading(let loading) = stage, loading == copy, let opening { await opening.value }
        return opened(copy)
    }

    /// Show `copy` as the core opened it, with no core asked: what a test holds the reader at.
    func hold(_ copy: MailCopy, _ opened: API.MessageOpened) {
        opening?.cancel()
        stage = .open(copy, opened)
    }

    /// Show `copy` opening until `head` answers, then open, with no core asked: what a test holds the reader at
    /// while the core reads a body.
    func hold(_ copy: MailCopy, until head: @escaping @MainActor @Sendable () async -> API.MessageOpened) {
        opening?.cancel()
        stage = .loading(copy)
        opening = Task { [weak self] in
            let opened = await head()
            guard !Task.isCancelled else { return }
            self?.stage = .open(copy, opened)
        }
    }

    /// The frame's document for `copy`, as the page's `bodyUrl` names it, under the scheme the frame's handler answers.
    static func frameURL(_ copy: MailCopy, images: Bool = false) -> URL? {
        let query = Core.query(["key": String(copy.key), "folder": copy.folder, "uid": String(copy.uid),
                                "images": images ? "1" : "0"])
        return URL(string: "\(FrameScheme.scheme)://mail\(FrameScheme.path)\(query)")
    }
}

/// What the reader's frame may load through the core: the mail body's own document and nothing else, so even a body
/// that got past every other wall reaches no other route.
enum FrameScheme {
    static let scheme = "mailmind-frame"
    static let path = "/api/message/body.html"

    /// The route's target for a URL the frame asks for, or nil for any URL that isn't a mail body's document.
    static func target(of url: URL) -> String? {
        guard url.scheme == scheme, url.host() == "mail", url.path(percentEncoded: true) == path else { return nil }
        return path + (url.query(percentEncoded: true).map { "?" + $0 } ?? "")
    }
}

/// When a message came, said as the list says it (the server's `rel_time`), for a message no row speaks for: its
/// header's date read, then "just now", "3h ago", "yesterday", "4d ago", "2w ago", else its month and day as the header
/// wrote them. A date that won't read is said as it is written.
@MainActor
enum MessageWhen {
    /// How long ago a header's date was, as the core says it on a list's row (`mm_kernel::relative::since`): counted in
    /// the person's calendar days, so it agrees with the day heads over the rows. The same day is "just now" within a
    /// minute and a half, then minutes or hours; the day before is "yesterday", then days within the week and weeks
    /// within a month; further back, or on a later day than today, the date as the header wrote it.
    static func said(_ header: String, now: Date = AppSeams.clock.now, calendar: Calendar = .current) -> String {
        guard let date = date(header) else { return header }
        let seconds = Int(now.timeIntervalSince(date).rounded(.down))
        let days = calendar.dateComponents([.day], from: calendar.startOfDay(for: date),
                                           to: calendar.startOfDay(for: now)).day ?? 0
        switch days {
        case 0 where seconds < 90: return String(localized: "just now")
        case 0 where seconds < 3600: return String(localized: "\(seconds / 60)m ago")
        case 0: return String(localized: "\(seconds / 3600)h ago")
        case 1: return String(localized: "yesterday")
        case 2..<7: return String(localized: "\(days)d ago")
        case 7..<30: return String(localized: "\(days / 7)w ago")
        default: return day(header) ?? header
        }
    }

    /// A header's date (RFC 5322), with or without its weekday and seconds, its zone as an offset or a name, and any
    /// comment after it.
    static func date(_ header: String) -> Date? {
        var text = header.trimmingCharacters(in: .whitespaces)
        if let comment = text.range(of: " (") { text = String(text[..<comment.lowerBound]) }
        for format in ["EEE, d MMM yyyy HH:mm:ss Z", "d MMM yyyy HH:mm:ss Z", "EEE, d MMM yyyy HH:mm Z",
                       "d MMM yyyy HH:mm Z", "EEE, d MMM yyyy HH:mm:ss zzz", "d MMM yyyy HH:mm:ss zzz"] {
            reader.dateFormat = format
            if let date = reader.date(from: text) { return date }
        }
        return nil
    }

    /// Its month and day as the header wrote them, in the sender's own day: "Nov 04".
    private static func day(_ header: String) -> String? {
        let words = header.split(separator: " ").map(String.init)
        guard let at = words.firstIndex(where: { months.contains($0) }), at > 0,
              let day = Int(words[at - 1]) else { return nil }
        return "\(words[at]) " + (day < 10 ? "0\(day)" : "\(day)")
    }

    private static let months: Set = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]

    private static let reader: DateFormatter = {
        let reader = DateFormatter()
        reader.locale = Locale(identifier: "en_US_POSIX")
        reader.timeZone = TimeZone(secondsFromGMT: 0)
        return reader
    }()
}
