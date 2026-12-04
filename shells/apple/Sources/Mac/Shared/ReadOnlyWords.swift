import Foundation

/// What the app says of read only (Settings › General's switch, `MAILMIND_PROFILE=read-only`), in the page's words and
/// then, where this run has the switch, where to turn it off:
/// the status's note while it is on, and what a person is told when the server turned down something that would have
/// reached a mail server (a 409 with `read_only`). The server says no up front, before anything is queued or hidden,
/// so nothing a person does waits for later: what they asked for didn't happen.
enum ReadOnlyWords {
    /// The status's note while read only is on.
    static var note: String { note(switchable: switchable) }

    /// What a person is told of something read only turned down.
    static var refused: String { refused(switchable: switchable) }

    /// What Send says while read only is on: the message didn't go, and stays to keep.
    static var notSent: String { notSent(switchable: switchable) }

    static func note(switchable: Bool) -> String {
        let note = String(localized: """
            Read only is on: MailMind changes nothing on your mail servers, so sending, filing and starring are turned \
            off.
            """)
        return switchable ? note + " " + turnOff : note
    }

    static func refused(switchable: Bool) -> String {
        let refused = String(localized: "Read only is on, so nothing was changed.")
        return switchable ? refused + " " + turnOff : refused
    }

    /// The refusal's words, said of a send: the page has none of its own for it, so its sentence names what didn't
    /// happen, as the note names sending among what is turned off.
    static func notSent(switchable: Bool) -> String {
        let refused = String(localized: "Read only is on, so nothing was sent.")
        return switchable ? refused + " " + turnOff : refused
    }

    /// What an Undo says of a group that only partly went back, where read only kept `waiting` of the `failed` members
    /// on the stack: they would have asked a server, so pressing ⌘Z again here only meets the same refusal.
    static func undoWaits(failed: Int, waiting: Int) -> String { undoWaits(failed: failed, waiting: waiting, switchable: switchable) }

    static func undoWaits(failed: Int, waiting: Int, switchable: Bool) -> String {
        let waits = waiting >= failed
            ? String(localized: "\(failed) couldn’t be restored while read only is on — undo again once it’s off")
            : String(localized: "\(failed) couldn’t be restored — \(waiting) of them wait until read only is off")
        return switchable ? waits + ". " + turnOff : waits
    }

    /// Where it is turned off: Settings › General's switch, which only a person's own run has
    /// (`ReadOnlyRun.switchable`). A demo or a test run is read only as it was started, and has no switch to name.
    private static let turnOff = String(localized: "Turn it off in Settings › General.")
    #if os(macOS)
    private static let switchable = CoreHome.isAPersonsRun()
    #else
    private static let switchable = false
    #endif

    /// Whether `error` is read only's refusal.
    static func refuses(_ error: any Error) -> Bool {
        (error as? Problem)?.isReadOnly == true
    }

    /// `refused` for read only's refusal, else `otherwise`. Read only is asked first, ahead of any other words a 409
    /// has (a send being tried, a draft changed elsewhere, too late to undo).
    static func said(_ error: any Error, else otherwise: @autoclosure () -> String) -> String {
        refuses(error) ? refused : otherwise()
    }
}
