import Foundation
import Observation

/// Step 0's only mode: a fictional mailbox of 100,000 messages, made on first launch in a folder of its own in
/// Application Support.
/// Every address in it is at example.test, and its key guards only fictional mail.
@MainActor
@Observable
final class Demo {
    enum Stage: Equatable {
        case starting
        case makingMailbox
        case open
        case failed(String)
    }

    nonisolated static let messages: UInt32 = 100_000

    private(set) var stage = Stage.starting
    /// The mailbox's one list, every account's Inbox, from its first reading on.
    private(set) var list: MailListModel?

    func start() async {
        guard stage == .starting else { return }
        do {
            let path = try Self.mailboxPath()
            if !FileManager.default.fileExists(atPath: path.path) {
                stage = .makingMailbox
                try await Task.detached(priority: .userInitiated) { try Self.makeMailbox(at: path) }.value
            }
            // Opening reads the disk, and may wait on it: never on the main thread.
            let session = try await Core.onQueue { try Session.open(database: path.path, key: fixtureKey()) }
            let list = MailListModel(.inboxes(grouped: false, only: nil), calls: DemoCore(session: session))
            self.list = list
            // The mailbox is open once its first rows have been read, and a list that couldn't be read says why.
            list.onceRead = { [weak self, weak list] in self?.stage = list?.problem.map(Stage.failed) ?? .open }
            list.start()
        } catch {
            stage = .failed(String(describing: error))
        }
    }

    /// Step 0's folder in Application Support: one of its own beside the app's, never inside the app's data folder
    /// (named for the bundle identifier), where a person's mail is kept.
    nonisolated static let folderName = "MailMind Step 0 Demo"

    nonisolated private static func mailboxPath() throws -> URL {
        let support = try FileManager.default.url(
            for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
        let folder = support.appending(path: folderName, directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        return folder.appending(path: "inbox-\(messages).db")
    }

    /// The core refuses a path where something already is, so a mailbox is made beside its final name and
    /// moved there whole: a launch cut short leaves nothing half-made in its place.
    nonisolated private static func makeMailbox(at path: URL) throws {
        let partial = path.appendingPathExtension("partial")
        try? FileManager.default.removeItem(at: partial)
        try buildFixture(path: partial.path, count: messages)
        try FileManager.default.moveItem(at: partial, to: path)
    }
}

/// Step 0's mailbox as the core a list asks: a store with no mail server behind it, so its lists are all it answers,
/// and nothing changes them.
struct DemoCore: CoreCalls {
    let session: Session

    func openList(_ list: MailList, keep: RowName?, shown: RowsShown) async throws -> OpenedList {
        try await Core.onQueue { try session.openList(list: list, shown: shown) }
    }

    func showRows(_ view: UInt32, _ shown: RowsShown) async throws -> ViewAnswer {
        try await Core.onQueue { try session.showRows(view: view, shown: shown) }
    }

    func hearChange(_ view: UInt32, keep: RowName?) async throws -> ViewAnswer {
        ViewAnswer(batch: nil, counts: nil)
    }

    func closeView(_ view: UInt32) async {
        try? await Core.onQueue { try session.closeView(view: view) }
    }

    func findRow(account: String, folder: String, uid: Int?, key: Int?) async throws -> MessageRow {
        throw Problem(Self.notHere)
    }

    func run(_ command: Command) async throws -> CommandDone { throw Problem(Self.notHere) }

    func send(_ method: String, _ target: String, _ body: Data, overLimit: Bool) async -> CoreAnswer { Self.notHere }

    private static let notHere = CoreAnswer(status: 404, contentType: "", headers: [], body: Data())
}
