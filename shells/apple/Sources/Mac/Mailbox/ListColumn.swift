#if os(macOS)
import AppKit
import SwiftUI

/// The list column: the place's head (its name, the Inbox's tabs, a search's scope, a lane's, the rows marked), its
/// mail, a lane or the Document Hub. The brief, in the pane beside the Inbox,
/// leaves the Inbox’s list here; an answer and the Screener stand here. The search field is the top bar's
/// (Mac/Meadow); what a person was last told, the palette, Move To, Save View and a sender's card float over the
/// window (`WindowOverlays`).
struct MailboxColumn: View {
    let app: MailApp
    @Bindable var mailbox: Mailbox
    @Environment(\.undoManager) private var undoManager
    @Environment(\.meadow) private var meadow

    var body: some View {
        VStack(spacing: 0) {
            // A place that is a page across the window (the paper trail) has a head of its own.
            if !(app.listed?.isDesk ?? false), !(app.place?.spansTheWindow == true && app.selection.copy == nil) {
                MeadowListHead(app: app, mailbox: mailbox)
            }
            // Mail that landed elsewhere, and what came in since you last looked (Mac/Assistant): above the place's
            // mail, as the page's pill stands above its list, so it never covers a row; not over an answer or a gate.
            if !(app.listed?.isDesk ?? false) { DeskNewMailPill() }
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .focusedSceneValue(\.mailbox, mailbox)
        .onAppear { mailbox.undoManager = undoManager }
        .onChange(of: undoManager) { was, now in
            // A window that closes loses its own, which isn't the one in front's.
            if now != nil || mailbox.undoManager === was { mailbox.undoManager = now }
        }
        // Every mail window has the one mailbox, and an Edit ▸ Undo of its own, about what was done in it.
        .onReceive(NotificationCenter.default.publisher(for: NSWindow.didBecomeKeyNotification)) { note in
            guard let undoManager, (note.object as? NSWindow)?.undoManager === undoManager else { return }
            mailbox.undoManager = undoManager
        }
    }

    @ViewBuilder private var content: some View {
        if case .desk(let screen)? = app.listed {
            DeskScreen(place: screen)
        } else if let documents = mailbox.documents {
            DocumentHub(mailbox: mailbox, model: documents)
        } else if let lane = mailbox.lane {
            LaneColumn(mailbox: mailbox, model: lane)
        } else if let list = app.list {
            MailboxTable(list: list, mailbox: mailbox, chosen: mailbox.marks,
                         showsAccount: app.listed?.showsAccount ?? true)
                .id(ObjectIdentifier(list))
        } else {
            ContentUnavailableView("Choose a mailbox", systemImage: "tray")
        }
    }
}

extension Place {
    /// One of the desk's screens.
    var isDesk: Bool {
        if case .desk = self { return true }
        return false
    }
}
#endif
