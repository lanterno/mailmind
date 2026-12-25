import Foundation
import Observation

#if os(macOS)
/// A lane's list (discovery/Lanes.tsx): Feed's newsletters and Paper Trail's receipts, read 200 at a time and 200 more
/// when asked (`Lists.read`). A lane shows its hits as cards or a ledger, which sums whole months, so it keeps all it
/// has read rather than only those near the screen.
@MainActor
@Observable
final class LaneModel {
    let lane: MailLane
    private(set) var hits: [MessageRow] = []
    private(set) var hasMore = false
    /// Set once the first read has come.
    private(set) var loaded = false
    /// The month the paper trail shows ("2026-03"), chosen there or the one of the receipt opened; nil is the newest.
    var month: String?
    /// It held hits and holds none now: what was there was filed or deleted, so it isn't empty "yet".
    private(set) var emptied = false
    private(set) var problem: String?
    /// What the lane holds none of, of what a person puts aside, as `MailListModel.leavesOut`.
    @ObservationIgnored private(set) var leavesOut: LeftOut?
    /// Run once, as the first read is done or refused: what waits on knowing which hits the lane holds.
    @ObservationIgnored var onceLoaded: (@MainActor () -> Void)?

    @ObservationIgnored private let list: MailList
    @ObservationIgnored private let calls: any CoreCalls
    @ObservationIgnored private var reach = Lists.pageSize
    @ObservationIgnored private var reading = 0
    /// Hits a verb is taking away, from a person's click until the core has answered, as `MailListModel.leaving`.
    @ObservationIgnored private var leaving: Set<MailCopy> = []

    init(_ lane: MailLane, list: MailList, calls: any CoreCalls) {
        self.lane = lane
        self.list = list
        self.calls = calls
    }

    /// Where `copy` stands among the hits, if it is there.
    func position(of copy: MailCopy) -> Int? {
        hits.firstIndex { MailCopy($0) == copy }
    }

    /// The hit j goes to with none open: the first, of the month the paper trail shows.
    var start: Int {
        month.flatMap { shown in hits.firstIndex { Ledger.yearMonth($0) == shown } } ?? 0
    }

    /// Take `copies` off the lane now, before the core has answered (`MailListModel.leave`).
    func leave(_ copies: Set<MailCopy>) {
        guard !copies.isEmpty else { return }
        leaving.formUnion(copies)
        let kept = hits.filter { !copies.contains(MailCopy($0)) }
        guard kept.count != hits.count else { return }
        emptied = kept.isEmpty
        hits = kept
    }

    /// The core has answered for `copies`: the lane read again says how it stands.
    func stay(_ copies: Set<MailCopy>) {
        leaving.subtract(copies)
    }

    /// Read the lane again from its top, as far as it has been read.
    func refresh() {
        reading += 1
        let (number, calls, list, reach) = (reading, calls, list, reach)
        Task {
            do {
                let read = try await Lists.read(calls, list, first: reach)
                guard number == reading else { return }
                let hits = read.rows.filter { !leaving.contains(MailCopy($0)) }
                emptied = hits.isEmpty && (emptied || !self.hits.isEmpty)
                self.hits = hits
                hasMore = read.total > read.rows.count
                leavesOut = read.leavesOut
                problem = nil
            } catch {
                guard number == reading else { return }
                problem = (error as? Problem)?.description ?? String(localized: "Search failed.")
            }
            loaded = true
            if let once = onceLoaded {
                onceLoaded = nil
                once()
            }
        }
    }

    /// Read 200 more.
    func more() {
        reach += Lists.pageSize
        refresh()
    }

    /// Change the hit for `copy` now, as the core has just changed it, until the lane is read again.
    func patch(_ copy: MailCopy, _ change: (inout MessageRow) -> Void) {
        guard let at = hits.firstIndex(where: { MailCopy($0) == copy }) else { return }
        change(&hits[at])
    }
}

#endif

/// The Document Hub (discovery/Docs.tsx): every attachment across the accounts, which the server filters, groups and
/// pages, so a search reaches every file and not only those read.
@MainActor
@Observable
final class DocumentsModel {
    /// How the files are shown: in sections by sender or by type, or newest first.
    enum Showing: String, CaseIterable, Identifiable {
        case sender
        case type
        case newest

        var id: String { rawValue }

        var title: String {
            switch self {
            case .sender: String(localized: "By sender")
            case .type: String(localized: "By type")
            case .newest: String(localized: "Newest")
            }
        }

        var grouping: API.DocumentGrouping? {
            switch self {
            case .sender: .sender
            case .type: .type
            case .newest: nil
            }
        }
    }

    /// The kind of file shown, or every kind.
    var kind: API.DocumentKind? {
        didSet { if kind != oldValue { reload() } }
    }
    var showing = Showing.sender {
        didSet { if showing != oldValue { reload() } }
    }
    /// What is typed in the hub's own search, read a moment after the typing stops.
    var typed = "" {
        didSet { if typed != oldValue { soon() } }
    }

    private(set) var docs: [API.Document] = []
    /// The first page's answer: the facets, the sections, how many match and how many there are.
    private(set) var first: API.Documents?
    private(set) var failed = false
    private(set) var readingMore = false

    @ObservationIgnored private let calls: any CoreCalls
    @ObservationIgnored private var read = 0
    @ObservationIgnored private var reading = 0
    @ObservationIgnored private var typing: Task<Void, Never>?

    init(calls: any CoreCalls) {
        self.calls = calls
    }

    /// How many more match than have been read.
    var left: Int {
        max(0, (first?.matched ?? 0) - read)
    }

    /// A section's name and count, by the id a file names it with.
    func section(_ id: String) -> API.DocumentSection? {
        first?.groups.first { $0.id == id }
    }

    /// The heading a file goes under: its section's name, or its kind's.
    func heading(of doc: API.Document) -> String {
        showing == .type ? Self.label(doc.kind) : section(doc.group).map(\.name).flatMap { $0.isEmpty ? nil : $0 }
            ?? String(localized: "No sender")
    }

    /// What the hub counts (`docCount`): the files shown, of how many match.
    var countText: String {
        guard let first else { return "" }
        let n = first.matched
        return "\(docs.count)\(left > 0 ? " of \(n)" : "") file\(n == 1 ? "" : "s")"
    }

    /// Read from the first page again.
    func reload() {
        reading += 1
        read = 0
        let number = reading
        Task {
            do {
                let page = try await page(offset: 0)
                guard number == reading else { return }
                first = page
                docs = []
                take(page)
                failed = false
            } catch {
                guard number == reading else { return }
                failed = true
            }
        }
    }

    /// The next page: from how far through the server's list, not how many are held, as new mail moves the rest along.
    func more() {
        guard !readingMore else { return }
        readingMore = true
        let number = reading
        Task {
            defer { readingMore = false }
            guard let page = try? await page(offset: read), number == reading else { return }
            take(page)
        }
    }

    private func take(_ page: API.Documents) {
        read += page.docs.count
        var seen = Set(docs.map(Self.id))
        docs += page.docs.filter { seen.insert(Self.id($0)).inserted }
    }

    private func soon() {
        typing?.cancel()
        typing = Task {
            try? await AppSeams.clock.sleep(for: .milliseconds(120))
            guard !Task.isCancelled else { return }
            reload()
        }
    }

    private func page(offset: Int) async throws -> API.Documents {
        let q = typed.trimmingCharacters(in: .whitespaces)
        return try await calls.get(API.Get.Documents.self, [
            "limit": String(200), "offset": String(offset), "kind": kind?.rawValue,
            "q": q.isEmpty ? nil : q, "group": showing.grouping?.rawValue,
        ])
    }

    /// One file, as the hub names it apart from the others.
    static func id(_ doc: API.Document) -> String {
        "\(doc.key):\(doc.uid):\(doc.folder)/\(doc.partId)/\(doc.filename)"
    }

    /// A kind's words, in the order the facets show them (`LABEL`).
    static func label(_ kind: API.DocumentKind) -> String {
        switch kind {
        case .pdf: String(localized: "PDFs")
        case .image: String(localized: "Images")
        case .doc: String(localized: "Docs")
        case .sheet: String(localized: "Sheets")
        case .slide: String(localized: "Slides")
        case .archive: String(localized: "Archives")
        case .text: String(localized: "Text")
        case .other: String(localized: "Other")
        }
    }

    #if os(macOS)
    /// Meadow's icon for a kind of file.
    static func icon(_ kind: API.DocumentKind) -> MeadowIcon {
        switch kind {
        case .pdf, .doc, .text: .file
        case .image: .image
        case .sheet: .table
        case .slide: .slides
        case .archive: .archive
        case .other: .clip
        }
    }
    #endif
}
