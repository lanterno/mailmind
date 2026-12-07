import Foundation

/// What the iPhone app says at the foot of its list: a move done, with its Undo, or one its server refused after the
/// tap. Outside `#if os(iOS)`, so the Mac's tests can read what an event has it say.
struct MobileNotice: Equatable {
    let id: UUID
    let text: String
    let subject: String?
    let undoable: Bool
    /// Something that didn't happen: a server's later no to a move, said with a warning rather than a tick.
    let refused: Bool

    init(_ text: String, id: UUID = UUID(), subject: String? = nil, undoable: Bool = false, refused: Bool = false) {
        self.id = id
        self.text = text
        self.subject = subject
        self.undoable = undoable
        self.refused = refused
    }

    /// What an event from the core has the app say, if anything: a move answered at the tap that its server refused
    /// after, in the page's words (`OutboxTray.givenBack`), with a warning and no Undo, in place of the notice before
    /// it and its Undo.
    @MainActor static func heard(_ event: CoreEvent) -> MobileNotice? {
        OutboxTray.givenBack(event).map { MobileNotice($0, refused: true) }
    }
}
