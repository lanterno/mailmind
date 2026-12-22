import SwiftUI

struct InboxView: View {
    let demo: Demo

    var body: some View {
        NavigationStack {
            content
                .navigationTitle("Inbox")
        }
    }

    @ViewBuilder private var content: some View {
        switch demo.stage {
        case .starting:
            Color.clear
        case .makingMailbox:
            ProgressView("Making a fictional mailbox of 100,000 messages")
        case .failed(let why):
            ContentUnavailableView("The mailbox did not open", systemImage: "exclamationmark.triangle",
                                   description: Text(why))
        case .open:
            if let list = demo.list { MessageList(model: list) }
        }
    }
}

/// The list holds positions only: each row is its position, and shows what the core sent for it or a placeholder.
/// The table is AppKit's or UIKit's (`MessageTable`): SwiftUI's `List` could not keep a deep scroll within a frame.
struct MessageList: View {
    let model: MailListModel

    var body: some View {
        MessageTable(model: model)
            .task(id: model.firstRowsAt) {
                if model.firstRowsAt != nil { await Measure.shared.firstRowsShown(model) }
            }
    }
}
