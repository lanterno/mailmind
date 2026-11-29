#if os(iOS)
import SwiftUI

struct MobileFolder: Hashable {
    let account: String
    let name: String
    var title: String { name.uppercased() == "INBOX" ? "Inbox" : name }
}

struct MobileFolders: View {
    let core: Core
    let accounts: [API.AccountRow]
    let current: MobileFolder?
    let choose: (MobileFolder?) -> Void
    @State private var folders: [String: [API.RailFolder]] = [:]
    @State private var problems: [String: String] = [:]
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            List {
                Button { select(nil) } label: {
                    HStack {
                        Label("All Inboxes", systemImage: "tray.2")
                        Spacer()
                        if current == nil { Image(systemName: "checkmark") }
                    }
                }
                ForEach(accounts.compactMap(\.email), id: \.self) { email in
                    Section(email) {
                        if let items = folders[email] {
                            ForEach(items, id: \.name) { folder in
                                let choice = MobileFolder(account: email, name: folder.name)
                                Button { select(choice) } label: {
                                    HStack {
                                        Label(choice.title, systemImage: icon(folder.role))
                                        Spacer()
                                        if choice == current { Image(systemName: "checkmark") }
                                        if folder.unseen > 0 { Text(folder.unseen, format: .number).foregroundStyle(.secondary) }
                                    }
                                }
                            }
                        } else if let problem = problems[email] {
                            Text(problem).foregroundStyle(.secondary)
                            Button("Try Again") { Task { await load(email) } }
                        } else { ProgressView().task { await load(email) } }
                    }
                }
            }
            .navigationTitle("Mailboxes")
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Close") { dismiss() } } }
        }
        .presentationDetents([.medium, .large])
    }

    private func load(_ email: String) async {
        do {
            folders[email] = try await core.get(API.Get.Folders.self, ["account": email]).folders
            problems[email] = nil
        } catch { problems[email] = mobileProblem(error) }
    }

    private func select(_ value: MobileFolder?) { choose(value); dismiss() }
    private func icon(_ role: String) -> String {
        switch role.lowercased() {
        case "inbox": "tray"
        case "drafts": "doc"
        case "sent": "paperplane"
        case "trash": "trash"
        case "archive": "archivebox"
        default: "folder"
        }
    }
}
#endif
