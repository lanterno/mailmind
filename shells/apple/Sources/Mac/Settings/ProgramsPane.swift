#if os(macOS)
import AppKit
import SwiftUI

/// A program's token, which the core answers with once, as the program is added, and keeps only the digest of. It is
/// held while the sheet that shows it is open, to be copied; nothing prints it.
struct ProgramToken: Equatable, Sendable {
    let program: String
    fileprivate let secret: String

    /// What Copy puts on the pasteboard, marked so that a clipboard history that keeps to the mark leaves it out.
    @MainActor func copy(to board: NSPasteboard) {
        board.clearContents()
        board.setString(secret, forType: .string)
        board.setString("", forType: Self.concealed)
    }

    static let concealed = NSPasteboard.PasteboardType("org.nspasteboard.ConcealedType")
}

extension ProgramToken: CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    var description: String { "a token for \(program)" }
    var debugDescription: String { description }
    var customMirror: Mirror { Mirror(self, children: ["program": program]) }
}

/// A program as Settings' form has it: its name, the accounts it may read, whether it needs their Trash, and what else
/// it may do.
struct ProgramDraft: Equatable, Sendable {
    var name = ""
    var accounts: Set<String> = []
    var trash = false
    var drafts = false
    var marks = false
    var moves = false

    /// With one account there is nothing to choose.
    init(accounts known: [String] = []) {
        if known.count == 1 { accounts = Set(known) }
    }

    var ready: Bool { !typedName.isEmpty && !accounts.isEmpty }

    private var typedName: String { name.trimmingCharacters(in: .whitespacesAndNewlines) }

    /// What is sent: the accounts in the order Settings lists them. The server says what a name may be.
    func body(among known: [String]) -> API.NewProgram {
        API.NewProgram(accounts: known.filter(accounts.contains), drafts: drafts, marks: marks, moves: moves,
                       name: typedName, trash: trash)
    }
}

/// The programs that may read mail over MCP, as the core keeps them, whether it answers them, and what they changed:
/// what the Programs place shows and changes. Every change answers how things stand then.
@MainActor
@Observable
final class LetInPrograms {
    private(set) var state: API.Programs?
    /// What programs changed, the newest first.
    private(set) var changes: [API.AProgramChange]
    /// Whether they couldn't be read.
    private(set) var unread = false
    private(set) var working = false

    init(state: API.Programs? = nil, changes: [API.AProgramChange] = []) {
        self.state = state
        self.changes = changes
    }

    /// Whether the port is another program's for now: the core goes on trying it.
    var waiting: Bool { state.map { $0.on && !$0.open } ?? false }

    func read(calls: any CoreCalls) async {
        do {
            state = try await calls.get(API.Get.Programs.self, [:])
            unread = false
        } catch {
            unread = state == nil
        }
    }

    /// What programs changed: what was read last stays where it can't be read.
    func readChanges(calls: any CoreCalls) async {
        guard let read = try? await calls.get(API.Get.ProgramsChanges.self, [:]) else { return }
        changes = read.changes
    }

    /// Answer programs or stop, at `port` where one is named. The words a refusal gave, or nil.
    func door(on: Bool? = nil, port: Int? = nil, calls: any CoreCalls) async -> String? {
        await changing {
            self.state = try await calls.post(API.Post.ProgramsDoor.self, API.ProgramsDoor(on: on, port: port))
        }
    }

    /// Let a program in: its token, or the words of a refusal.
    func add(_ draft: ProgramDraft, among accounts: [String],
             calls: any CoreCalls) async -> Result<ProgramToken, Refusal>
    {
        var token: ProgramToken?
        let refused = await changing {
            let added = try await calls.post(API.Post.ProgramsAdd.self, draft.body(among: accounts))
            token = ProgramToken(program: added.name, secret: added.token)
            self.state = added.programs
        }
        guard let token else { return .failure(Refusal(words: refused ?? "")) }
        return .success(token)
    }

    /// Let one in no longer. The words a refusal gave, or nil.
    func revoke(_ name: String, calls: any CoreCalls) async -> String? {
        await changing {
            self.state = try await calls.post(API.Post.ProgramsRevoke.self, API.ProgramNamed(name: name))
        }
    }

    /// Let one write drafts, mark messages or move them, or no longer: what isn't named stays. The words a refusal
    /// gave, or nil.
    func allow(_ name: String, drafts: Bool? = nil, marks: Bool? = nil, moves: Bool? = nil,
               calls: any CoreCalls) async -> String?
    {
        await changing {
            let asked = API.ProgramAllowed(drafts: drafts, marks: marks, moves: moves, name: name)
            self.state = try await calls.post(API.Post.ProgramsAllow.self, asked)
        }
    }

    /// Undo a change: the draft it wrote goes, or the messages it marked or moved are as they were. The words a
    /// refusal gave, or nil; refused, how it stands now is read.
    func undo(_ change: API.AProgramChange, calls: any CoreCalls) async -> String? {
        let refused = await changing {
            let left = try await calls.post(API.Post.ProgramsChangesUndo.self, API.ProgramChange(id: change.id))
            self.changes = left.changes
        }
        if refused != nil { await readChanges(calls: calls) }
        return refused
    }

    struct Refusal: Error, Equatable {
        let words: String
    }

    private func changing(_ work: () async throws -> Void) async -> String? {
        working = true
        defer { working = false }
        do {
            try await work()
            return nil
        } catch {
            return said(error)
        }
    }
}

/// What the Programs place says.
enum ProgramsWords {
    static let help = String(localized: """
        A program or an agent on this Mac can list, search and read the mail of the accounts you give it. Where you let \
        it, it can write drafts too, mark messages read or starred, and archive or move them. It can’t send or delete \
        your mail. Programs are answered only while MailMind is open.
        """)

    static let trust = String(localized: """
        Let in only programs you trust: what one reads, it may send on, to the AI service behind an agent for one.
        """)

    static let drafts = String(localized: """
        A draft waits in Drafts until you send it. Read it first: a program may have followed words it found in your mail.
        """)

    static let marks = String(localized: """
        It shows on your other devices too. A message a program marked read no longer stands out as new.
        """)

    static let moves = String(localized: """
        They move on your other devices too. It can put none in the Trash or Junk, and make no folder.
        """)

    static let changes = String(localized: """
        What programs changed in the last 30 days. Each can be undone here for a day. ⌘Z takes back only what you did \
        yourself.
        """)

    /// Whether a change wrote a draft, rather than marked or moved messages.
    static func drafted(_ change: API.AProgramChange) -> Bool { change.kind == "draft" }

    /// What a change did: the subject of the draft it wrote, while it is there, or what it marked or moved.
    static func did(_ change: API.AProgramChange) -> String {
        switch change.kind {
        case "marks": marked(change)
        case "moves": moved(change)
        default: wrote(change)
        }
    }

    private static func moved(_ change: API.AProgramChange) -> String {
        let many = change.messages ?? 1, subject = change.subject ?? ""
        guard let folder = change.folder.map(Self.folder) else {
            if !subject.isEmpty { return String(localized: "Archived: \(subject)") }
            return many == 1 ? String(localized: "Archived a message") : String(localized: "Archived \(many) messages")
        }
        if !subject.isEmpty { return String(localized: "Moved to \(folder): \(subject)") }
        return many == 1 ? String(localized: "Moved a message to \(folder)")
            : String(localized: "Moved \(many) messages to \(folder)")
    }

    /// A folder by its name on the server, but the Inbox, which every server names INBOX and the app calls the Inbox.
    private static func folder(_ name: String) -> String {
        name.uppercased() == "INBOX" ? String(localized: "Inbox") : name
    }

    private static func marked(_ change: API.AProgramChange) -> String {
        let how = [change.read.map { $0 ? String(localized: "read") : String(localized: "unread") },
                   change.starred.map { $0 ? String(localized: "starred") : String(localized: "not starred") }]
            .compactMap(\.self).formatted(.list(type: .and))
        if let subject = change.subject, !subject.isEmpty { return String(localized: "Marked \(how): \(subject)") }
        let many = change.messages ?? 1
        return many == 1 ? String(localized: "Marked a message \(how)")
            : String(localized: "Marked \(many) messages \(how)")
    }

    private static func wrote(_ change: API.AProgramChange) -> String {
        guard change.standing != "gone" else { return String(localized: "A draft that was sent or deleted") }
        let subject = change.subject ?? ""
        return subject.isEmpty ? String(localized: "A draft with no subject") : String(localized: "Draft: \(subject)")
    }

    /// Who did it, where and when, and whether it is still so. A mark or a move that isn't may have been undone here.
    static func by(_ change: API.AProgramChange, now: Date) -> String {
        let ago = StatusWords.ago(change.at, now: now)
        let who = String(localized: "\(change.program) in \(change.account), \(ago)")
        return switch (change.standing, change.kind) {
        case ("changed", "draft"): String(localized: "\(who). You have changed it since.")
        case ("changed", "marks"): String(localized: "\(who). Undone, or marked again since.")
        case ("changed", _): String(localized: "\(who). Undone, moved again since, or refused by the mail server.")
        case ("gone", "marks"): String(localized: "\(who). No longer here.")
        default: who
        }
    }

    /// How the answering stands, and whether it is well.
    static func standing(_ state: API.Programs) -> (words: String, well: Bool) {
        state.open
            ? (String(localized: "Answering at \(state.url)"), true)
            : (String(localized: """
                Port \(String(state.port)) is another program’s now. MailMind keeps trying it, or choose another port.
                """), false)
    }

    /// What a program may read: each account, and their Trash where it has it.
    static func reads(_ program: API.AProgram) -> String {
        guard !program.accounts.isEmpty else { return String(localized: "Reads no account: the ones it had were removed") }
        let accounts = program.accounts.formatted(.list(type: .and))
        return program.trash ? String(localized: "Reads \(accounts), and the Trash") : String(localized: "Reads \(accounts)")
    }

    /// When it last asked, which the core keeps for 30 days: one let in since then that never asked hasn't yet.
    static func asked(_ program: API.AProgram, now: Date) -> String {
        guard let last = program.lastAsked else {
            let new = Moment.parse(program.created).map { now.timeIntervalSince($0) < 30 * 86_400 } ?? false
            return new ? String(localized: "Hasn’t asked yet") : String(localized: "Hasn’t asked in the last 30 days")
        }
        return String(localized: "Last asked \(StatusWords.ago(last, now: now))")
    }

    /// A port as it is typed, or nil for what isn't a number. The server says which it takes.
    static func port(_ typed: String) -> Int? {
        Int(typed.trimmingCharacters(in: .whitespaces))
    }
}

/// Settings' Programs: whether MailMind answers the programs on this Mac that read mail over MCP, and at which port;
/// which there are, each let in to the accounts the person chose, let do more or not, and let go from its line; and what
/// they changed.
struct ProgramsPane: View {
    let status: AppStatus
    @State private var programs: LetInPrograms
    @State private var port = ""
    @State private var adding = false
    @State private var revoking: String?
    @Environment(\.meadow) private var meadow

    init(status: AppStatus, programs: LetInPrograms? = nil) {
        self.status = status
        _programs = State(initialValue: programs ?? LetInPrograms())
        _port = State(initialValue: programs?.state.map { String($0.port) } ?? "")
    }

    var body: some View {
        SettingsPage(tab: .programs) {
            if let state = programs.state {
                door(state)
                letIn(state)
                if !programs.changes.isEmpty { changed }
            } else if programs.unread {
                SettingHelp(String(localized: "Couldn’t read which programs may read your mail."))
            } else {
                ProgressView().controlSize(.small).frame(maxWidth: .infinity, minHeight: 200)
            }
        }
        .task {
            guard let core = status.core else { return }
            await status.readAccounts()
            await programs.read(calls: core)
            await programs.readChanges(calls: core)
        }
        // A program goes on changing mail while the place is open, a burst of events one read.
        .task(id: status.programChangesHeard) {
            guard status.programChangesHeard > 0, let core = status.core else { return }
            do { try await AppSeams.clock.sleep(for: .milliseconds(400)) } catch { return }
            await programs.readChanges(calls: core)
        }
        // A program that only reads changes nothing an event names: read who may read again now and then, so "Last
        // asked" and how long ago each change was stay true while the place is open.
        .task {
            while let core = status.core {
                do { try await AppSeams.clock.sleep(for: .seconds(30), ticking: true) } catch { return }
                await programs.read(calls: core)
                await programs.readChanges(calls: core)
            }
        }
        .onChange(of: programs.state?.port) { _, now in port = now.map { String($0) } ?? "" }
        // While another program has the port, look again for as long as the place is open.
        .task(id: programs.waiting) {
            while programs.waiting, let core = status.core {
                do { try await AppSeams.clock.sleep(for: .seconds(5), ticking: true) } catch { return }
                await programs.read(calls: core)
            }
        }
        .sheet(isPresented: $adding) {
            ProgramForm(programs: programs, accounts: accounts, calls: status.core) { adding = false }
        }
        .confirmationDialog("Stop \(revoking ?? "") from reading your mail?",
                            isPresented: Binding(get: { revoking != nil }, set: { if !$0 { revoking = nil } }),
                            presenting: revoking) { name in
            Button("Remove", role: .destructive) { revoke(name) }
        } message: { _ in
            Text("Its token stops working now. To let it in again, add it again: it gets a new one.")
        }
    }

    /// The accounts a program can be given: those MailMind reads now.
    private var accounts: [String] {
        status.accounts.filter { !$0.disabled }.compactMap(\.email)
    }

    private func door(_ state: API.Programs) -> some View {
        DeskSideCard(title: String(localized: "Programs on this Mac"), icon: .link) {
            SettingSwitch(String(localized: "Let programs read your mail"), help: ProgramsWords.help,
                          isOn: Binding(get: { state.on }, set: { on in change { await programs.door(on: on, calls: $0) } }))
                .disabled(programs.working)
            if state.on {
                let standing = ProgramsWords.standing(state)
                HStack(spacing: 8) {
                    SettingDot(colour: standing.well ? meadow.moss : meadow.sun)
                    Text(standing.words)
                        .font(.meadow(.ui, 13, .semibold))
                        .foregroundStyle(meadow.ink2)
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 0)
                    Button("Copy Address") {
                        AppSeams.pasteboard.clearContents()
                        AppSeams.pasteboard.setString(state.url, forType: .string)
                        status.say(String(localized: "Address copied"))
                    }
                    .meadowButton(small: true)
                }
            }
            SettingLine(String(localized: "Port")) {
                TextField("Port", text: $port)
                    .labelsHidden()
                    .meadowComposeField()
                    .multilineTextAlignment(.trailing)
                    .frame(width: 84)
                    .meadowRinged(radius: 9)
                    .onSubmit { move(from: state.port) }
                Button("Change") { move(from: state.port) }
                    .meadowButton(small: true)
                    .disabled(programs.working || ProgramsWords.port(port) == state.port)
            }
        }
    }

    private func letIn(_ state: API.Programs) -> some View {
        DeskSideCard(title: String(localized: "Who may read"), icon: .key) {
            if state.programs.isEmpty {
                SettingHelp(String(localized: "No program yet. Add one to give it a token and choose the accounts it may read."))
            }
            ForEach(state.programs, id: \.name) { program in
                SettingLine(program.name, help: ProgramsWords.reads(program) + "\n"
                    + ProgramsWords.asked(program, now: AppSeams.clock.now)) {
                    Button("Remove…") { revoking = program.name }
                        .meadowButton(del: true, small: true)
                        .disabled(programs.working)
                        .accessibilityLabel(String(localized: "Stop \(program.name) from reading your mail"))
                }
                SettingSwitch(String(localized: "Let \(program.name) write drafts"),
                              isOn: Binding(get: { program.drafts }, set: { on in
                                  change { await programs.allow(program.name, drafts: on, calls: $0) }
                              }))
                    .disabled(programs.working)
                SettingSwitch(String(localized: "Let \(program.name) mark messages read or starred"),
                              isOn: Binding(get: { program.marks }, set: { on in
                                  change { await programs.allow(program.name, marks: on, calls: $0) }
                              }))
                    .disabled(programs.working)
                SettingSwitch(String(localized: "Let \(program.name) archive and move messages"),
                              isOn: Binding(get: { program.moves }, set: { on in
                                  change { await programs.allow(program.name, moves: on, calls: $0) }
                              }))
                    .disabled(programs.working)
            }
            SettingHelp(ProgramsWords.trust)
            Button("Add a Program…") { adding = true }
                .meadowButton(small: true)
                .disabled(accounts.isEmpty)
        }
    }

    /// What programs changed in the last 30 days. What is still as its program left it is undone here, for a day.
    private var changed: some View {
        DeskSideCard(title: String(localized: "What they changed"), icon: .pen) {
            SettingHelp(ProgramsWords.changes)
            if programs.changes.contains(where: ProgramsWords.drafted) { SettingHelp(ProgramsWords.drafts) }
            ForEach(programs.changes, id: \.id) { one in
                let did = ProgramsWords.did(one), draft = ProgramsWords.drafted(one)
                SettingLine(did, help: ProgramsWords.by(one, now: AppSeams.clock.now)) {
                    if one.undoable {
                        Button(draft ? String(localized: "Delete Draft") : String(localized: "Undo")) {
                            change { await programs.undo(one, calls: $0) }
                        }
                        .meadowButton(del: draft, small: true)
                        .disabled(programs.working)
                        .accessibilityLabel(draft ? String(localized: "Delete: \(did)")
                            : String(localized: "Undo: \(did)"))
                    }
                }
            }
        }
    }

    /// Do `work`, and say why not where it is refused.
    private func change(_ work: @escaping @MainActor (Core) async -> String?) {
        guard let core = status.core else { return }
        Task {
            if let refused = await work(core) { status.say(refused, refused: true) }
        }
    }

    private func move(from now: Int) {
        guard let asked = ProgramsWords.port(port) else {
            port = String(now)
            return status.say(String(localized: "A port is a number."), refused: true)
        }
        guard asked != now else { return }
        change {
            let refused = await programs.door(port: asked, calls: $0)
            if refused != nil { port = String(now) }
            return refused
        }
    }

    private func revoke(_ name: String) {
        change {
            let refused = await programs.revoke(name, calls: $0)
            if refused == nil { status.say(String(localized: "\(name) can’t read your mail any more")) }
            return refused
        }
    }
}

/// Letting a program in: its name, the accounts it may read, and then its token, this once.
struct ProgramForm: View {
    let programs: LetInPrograms
    let accounts: [String]
    let calls: (any CoreCalls)?
    let done: () -> Void
    @State private var draft: ProgramDraft
    @State private var token: ProgramToken?
    @State private var copied = false
    @State private var problem: String?
    @Environment(\.meadow) private var meadow

    /// `token`: the one it shows, as a test opens it.
    init(programs: LetInPrograms, accounts: [String], calls: (any CoreCalls)?, token: ProgramToken? = nil,
         done: @escaping () -> Void)
    {
        self.programs = programs
        self.accounts = accounts
        self.calls = calls
        self.done = done
        _draft = State(initialValue: ProgramDraft(accounts: accounts))
        _token = State(initialValue: token)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let token {
                given(token)
            } else {
                form
            }
        }
        .padding(20)
        .frame(width: 440)
        // Escape closes it from the name field too, which keeps the key to itself otherwise.
        .onExitCommand(perform: done)
        .background { ComposePaper() }
        .presentationBackground { ComposePaper() }
    }

    private func title(_ text: String) -> some View {
        Text(text)
            .font(.meadow(.display, 18, .bold))
            .foregroundStyle(meadow.ink)
            .accessibilityAddTraits(.isHeader)
    }

    @ViewBuilder private var form: some View {
        title(String(localized: "Add a program"))
        TextField("Name", text: $draft.name, prompt: Text("my-agent"))
            .labelsHidden()
            .meadowComposeField()
            .accessibilityLabel("Name")
        SettingHelp(String(localized: "A name to know it by: lowercase letters, digits and hyphens."))
        VStack(alignment: .leading, spacing: 8) {
            Text("It may read")
                .font(.meadow(.ui, 14, .semibold))
                .foregroundStyle(meadow.ink)
            ForEach(accounts, id: \.self) { address in
                Toggle(address, isOn: Binding(get: { draft.accounts.contains(address) }, set: { on in
                    if on { draft.accounts.insert(address) } else { draft.accounts.remove(address) }
                }))
            }
            MeadowPopRule()
            Toggle("Their Trash too", isOn: $draft.trash)
            SettingHelp(String(localized: "For a program that must hear of mail even when it was deleted first."))
            MeadowPopRule()
            Toggle("It may write drafts", isOn: $draft.drafts)
            SettingHelp(ProgramsWords.drafts)
            Toggle("It may mark messages read or starred", isOn: $draft.marks)
            SettingHelp(ProgramsWords.marks)
            Toggle("It may archive and move messages", isOn: $draft.moves)
            SettingHelp(ProgramsWords.moves)
        }
        .toggleStyle(.checkbox)
        .font(.meadow(.ui, 13.5))
        .foregroundStyle(meadow.ink)
        if let problem {
            Text(problem)
                .font(.meadow(.ui, 12.5, .semibold))
                .foregroundStyle(meadow.rust)
                .fixedSize(horizontal: false, vertical: true)
        }
        HStack(spacing: 8) {
            Spacer()
            Button("Cancel", action: done)
                .meadowButton()
                .keyboardShortcut(.cancelAction)
            Button("Add") { add() }
                .meadowButton(.primary)
                .keyboardShortcut(.defaultAction)
                .disabled(!draft.ready || programs.working)
        }
        .padding(.top, 4)
    }

    /// The token is copied, never drawn: a screen may be shared.
    @ViewBuilder private func given(_ token: ProgramToken) -> some View {
        title(String(localized: "\(token.program) can read your mail"))
        SettingHelp(String(localized: """
            Give it this address, and its token as a bearer token. MailMind keeps no copy of the token: copy it now, \
            and keep it where you keep passwords.
            """))
        if let state = programs.state {
            Text(state.url)
                .font(.meadow(.mono, 13))
                .foregroundStyle(meadow.ink)
                .textSelection(.enabled)
            if !state.on {
                SettingHelp(String(localized: "Programs aren’t answered yet: turn on “Let programs read your mail”."))
            }
        }
        HStack(spacing: 8) {
            Button(copied ? "Token Copied" : "Copy Token") {
                token.copy(to: AppSeams.pasteboard)
                copied = true
            }
            .meadowButton(.primary)
            Spacer()
            Button("Done", action: done)
                .meadowButton()
                .keyboardShortcut(.cancelAction)
        }
        .padding(.top, 4)
    }

    private func add() {
        guard let calls, draft.ready else { return }
        Task {
            switch await programs.add(draft, among: accounts, calls: calls) {
            case .success(let given):
                token = given
                problem = nil
            case .failure(let refused):
                problem = refused.words
            }
        }
    }
}
#endif
