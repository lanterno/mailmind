import Foundation

/// What the iPhone app says at the foot of its list: what was done, with its Undo, or what a mail server refused after
/// the tap. Outside `#if os(iOS)`, as `MobileMailbox` is, so the Mac's tests can read it.
struct MobileNotice: Equatable {
    private let id = UUID()
    let text: String
    /// The message it is about.
    var subject: String?
    /// What Undo takes back; nil where nothing can be taken back.
    var undo: Undoable?
    /// Something that didn't happen, or not wholly: a server's later no to a change, an Undo that left some. Said with
    /// a warning rather than a tick.
    var refused = false
    /// An Undo still under way, which what came of it takes the place of.
    var underWay = false

    init(_ text: String, subject: String? = nil, undo: Undoable? = nil, refused: Bool = false, underWay: Bool = false) {
        self.text = text
        self.subject = subject
        self.undo = undo
        self.refused = refused
        self.underWay = underWay
    }

    /// The symbol beside its words.
    var symbol: String {
        if refused { return "exclamationmark.triangle.fill" }
        return underWay ? "arrow.uturn.backward.circle.fill" : "checkmark.circle.fill"
    }

    /// What an event from the core has the app say, if anything: a change answered at the tap that its server refused
    /// after, in the page's words (`OutboxTray.givenBack`), with a warning and no Undo, in place of the notice before
    /// it and its Undo.
    @MainActor static func heard(_ event: CoreEvent) -> MobileNotice? {
        OutboxTray.givenBack(event).map { MobileNotice($0, refused: true) }
    }
}
