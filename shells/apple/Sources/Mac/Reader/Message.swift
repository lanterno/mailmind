#if os(macOS)
import SwiftUI

// A message in the pane's document (#44), as the mockup's `.msg` draws it: who it is from, to whom and when, the
// trust line (where it is from and what its frame keeps out), then what `MessageContent` holds: the invite, the body
// and its files. A conversation's earlier messages stand above the latest as one line each, and open in place.

/// What a message's head and trust line say.
enum MessageWords {
    /// Where a mail is from, as the trust line says it: a sender MailMind has mail from before, and how much; one it
    /// has none from; or no sender to say.
    enum From: Equatable {
        case known(domain: String, relation: String)
        case external(domain: String)
        case unknown
    }

    /// "to you" when one of yours is among the To (or none is named), else the first one named; and how many more.
    /// A draft is yours to send, so its head names whom it goes to, one of your own accounts among them, as the page's
    /// does, and nothing while it names no one.
    static func toWhom(_ to: String, mine: Set<String>, draft: Bool = false) -> String {
        let addresses = Addresses.parse(to).map { $0.lowercased() }
        if draft && addresses.isEmpty { return "" }
        let mine = draft ? [] : mine
        let more = addresses.count > 1 ? String(localized: " and \(addresses.count - 1) more") : ""
        guard let first = addresses.first, !addresses.contains(where: { SendGuard.isMine($0, mine) }) else {
            return String(localized: "to you") + more
        }
        let named = (Addresses.split(to).first ?? "").split(separator: "<").first.map {
            $0.trimmingCharacters(in: CharacterSet.whitespaces.union(CharacterSet(charactersIn: "\"'")))
        } ?? ""
        let who = named.isEmpty || named.contains("@") ? first : named
        return String(localized: "to \(who)") + more
    }

    /// Whom a message is with, as the reader names them around it (the reply box, About, the trust line).
    struct OtherSide: Equatable {
        let name: String
        let address: String?
        /// Whether the message is yours (a draft, or mail you sent) and this is whom it went to, not who wrote it.
        let wentTo: Bool
    }

    /// Whether a message is your own: a draft, or mail from one of your addresses.
    static func isYours(_ opened: API.MessageOpened, mine: Set<String>) -> Bool {
        opened.isDraft == true || SendGuard.isMine((opened.fromAddr ?? "").lowercased(), mine)
    }

    /// Who wrote the message, or for your own the first of the people it went to (To, then Cc) that isn't you, by the
    /// name it was written with, as a reply to it goes on to them (`Seeds.reply`). Your own that went to no one else
    /// is named by who wrote it.
    static func otherSide(_ opened: API.MessageOpened, mine: Set<String>) -> OtherSide {
        if isYours(opened, mine: mine) {
            for entry in Addresses.entries(opened.to) + Addresses.entries(opened.cc) {
                let address = Addresses.first(entry)
                guard !SendGuard.isMine(address.lowercased(), mine) else { continue }
                return OtherSide(name: Addresses.name(entry) ?? address, address: address, wentTo: true)
            }
        }
        let name = opened.fromName.flatMap { $0.isEmpty ? nil : $0 } ?? opened.fromAddr ?? ""
        return OtherSide(name: name, address: opened.fromAddr, wentTo: false)
    }

    /// Where `sender` is from, as the server's facts on them have it.
    static func from(_ sender: String?, facts: API.SenderFacts?) -> From {
        guard let sender, let at = sender.lastIndex(of: "@") else { return .unknown }
        let domain = sender[sender.index(after: at)...].lowercased()
        guard !domain.isEmpty else { return .unknown }
        guard let facts, facts.count > 1 else { return .external(domain: domain) }
        let since = facts.firstAgo.flatMap { $0.isEmpty ? nil : String(localized: ", the first \($0) ago") } ?? ""
        return .known(domain: domain, relation: String(localized: "\(facts.count) messages\(since)"))
    }

    /// The trust line's other side: the frame's sandbox, and the trackers it kept out.
    static func sandbox(blocked: Int) -> String {
        sandbox(blocked > 0 ? .held(blocked) : .none)
    }

    /// The frame's sandbox, and what became of the mail's remote images.
    static func sandbox(_ images: RemoteImages) -> String {
        switch images {
        case .none: String(localized: "Sandboxed")
        case .held(let blocked): String(localized: "Sandboxed · \(blocked) tracker\(blocked == 1 ? "" : "s") blocked")
        case .shown: String(localized: "Sandboxed · images shown")
        case .always: String(localized: "Sandboxed · this sender’s images always show")
        }
    }
}

/// What became of a mail's remote images, which can tell a sender the mail was opened: it has none, they are held
/// back, a person asked to see this message's, or they said this sender's always show.
enum RemoteImages: Equatable {
    case none
    case held(Int)
    case shown
    case always

    /// `remote`: how many the mail has, as the server counts them with all held back.
    static func of(remote: Int, shown: Bool, always: Bool) -> RemoteImages {
        if remote <= 0 { return .none }
        if always { return .always }
        return shown ? .shown : .held(remote)
    }
}

/// The message's head (`.msg-h`): the sender's avatar with the account's dot, their name, their address and to whom,
/// and when.
struct MessageHead: View {
    let opened: API.MessageOpened
    /// When, as the list says it, else as the message's header does.
    var when: String?
    var account: Color?
    let mine: Set<String>
    @Environment(\.meadow) private var meadow
    @State private var details = false

    private var name: String {
        [opened.fromName, opened.fromAddr].compactMap { $0 }.first { !$0.isEmpty }
            ?? String(localized: "(unknown sender)")
    }

    private var addressedTo: String {
        [opened.fromAddr == name ? "" : opened.fromAddr ?? "",
         MessageWords.toWhom(opened.to, mine: mine, draft: opened.isDraft == true)]
            .filter { !$0.isEmpty }.joined(separator: " · ")
    }

    private var time: String {
        when.flatMap { $0.isEmpty ? nil : $0 } ?? MessageWhen.said(opened.date)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 10) {
                MeadowAvatar(name: name, size: .large, account: account)
                VStack(alignment: .leading, spacing: 2) {
                    Text(verbatim: name)
                        .font(.meadow(.ui, 16, .semibold))
                        .foregroundStyle(meadow.ink)
                        .lineLimit(1)
                    Text(verbatim: addressedTo)
                        .font(.meadow(.ui, 13))
                        .foregroundStyle(meadow.ink2)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    if !opened.cc.isEmpty {
                        Text("Cc \(opened.cc)")
                            .font(.meadow(.ui, 12))
                            .foregroundStyle(meadow.ink3)
                            .lineLimit(1)
                    }
                }
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(Text(verbatim: [name, addressedTo, opened.cc.isEmpty ? "" : String(localized: "Cc \(opened.cc)"), time]
                    .filter { !$0.isEmpty }.joined(separator: ", ")))
                .accessibilityAddTraits(.isHeader)
                VStack(alignment: .trailing, spacing: 2) {
                    Text(verbatim: time)
                        .font(.meadow(.ui, 12, .medium))
                        .monospacedDigit()
                        .foregroundStyle(meadow.ink3)
                        .lineLimit(1)
                        .help(opened.date)
                        .accessibilityHidden(true)
                    MessageDetailsButton(expanded: $details)
                }
            }
            if details { MessageEnvelope(opened: opened).transition(.opacity) }
        }
    }
}

private struct MessageDetailsButton: View {
    @Binding var expanded: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.layoutDirection) private var direction
    @Environment(\.meadow) private var meadow
    @FocusState private var focused: Bool

    var body: some View {
        Button {
            withAnimation(reduceMotion ? nil : .easeInOut(duration: 0.16)) { expanded.toggle() }
        } label: {
            HStack(spacing: 3) {
                Text("Details")
                MeadowIconView(.down, size: 11)
                    .rotationEffect(.degrees(expanded ? 0 : (direction == .rightToLeft ? 90 : -90)))
                    .accessibilityHidden(true)
            }
            .font(.meadow(.ui, 12, .semibold))
            .foregroundStyle(meadow.primaryInk)
            .padding(.horizontal, 3)
            .frame(minHeight: 21)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .focused($focused)
        .focusEffectDisabled()
        .meadowFocusRing(focused)
        .accessibilityLabel("Message details")
        .accessibilityValue(expanded ? "Expanded" : "Collapsed")
        .help("Full addresses, date and receiving account")
    }
}

/// The actual message headers stay selectable and wrap in a narrow reading pane.
private struct MessageEnvelope: View {
    let opened: API.MessageOpened
    @Environment(\.meadow) private var meadow

    var body: some View {
        Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: 12, verticalSpacing: 6) {
            field("From", opened.fromAddr ?? opened.fromName ?? "")
            field("Reply-To", opened.replyTo)
            field("To", opened.to)
            field("Cc", opened.cc)
            field("Date", opened.date)
            field("Account", opened.account)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(12)
        .background(meadow.paper2, in: RoundedRectangle(cornerRadius: 10))
        .accessibilityElement(children: .contain)
    }

    @ViewBuilder private func field(_ label: LocalizedStringKey, _ value: String) -> some View {
        if !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            GridRow(alignment: .firstTextBaseline) {
                Text(label)
                    .font(.meadow(.ui, 12, .semibold))
                    .foregroundStyle(meadow.ink3)
                    .fixedSize()
                Text(verbatim: value)
                    .font(.meadow(.ui, 13))
                    .foregroundStyle(meadow.ink)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .accessibilityElement(children: .combine)
        }
    }
}

/// The trust line (`.trust`): where the mail is from, and that its frame is a sandbox with what it kept out, with
/// the images it held back a click away, for this message or for every one from its sender.
struct TrustLine: View {
    let from: MessageWords.From
    var images = RemoteImages.none
    /// Load this message's remote images, while they are held back.
    var show: (() -> Void)?
    /// Always show this sender's images (true), or stop (false); nil where there is no sender to remember.
    var always: ((Bool) -> Void)?
    /// The sender, as the choice's help names them.
    var sender: String?
    @Environment(\.meadow) private var meadow

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 8) {
                origin.fixedSize()
                Spacer(minLength: 8)
                protection.fixedSize()
            }
            VStack(alignment: .leading, spacing: 6) {
                origin
                protection
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .font(.meadow(.ui, 12.5))
        .foregroundStyle(meadow.ink3)
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .background(meadow.paper2, in: RoundedRectangle(cornerRadius: 10))
        .accessibilityElement(children: .contain)
    }

    private var origin: some View {
        HStack(spacing: 6) {
            MeadowIconView(.shield, size: 15).accessibilityHidden(true)
            lead
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    private var protection: some View {
        HStack(spacing: 6) {
            Text(MessageWords.sandbox(images))
            if case .held = images, let show {
                choice("Show images", help: "Loading a remote image can let the sender know you opened this email",
                       action: show)
            }
            if let always {
                switch images {
                case .held, .shown:
                    choice("Always for this sender",
                           help: "Show images in every message from \(sender ?? String(localized: "this sender")), now and from now on") {
                        always(true)
                    }
                case .always:
                    choice("Stop", help: "Hold this sender’s images back again until you ask for them") {
                        always(false)
                    }
                case .none:
                    EmptyView()
                }
            }
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    private func choice(_ title: LocalizedStringKey, help: LocalizedStringKey, action: @escaping () -> Void)
        -> some View
    {
        Button(title, action: action)
            .buttonStyle(ReaderLinkStyle(size: 12))
            .focusEffectDisabled()
            .help(help)
            .accessibilityHint(help)
    }

    @ViewBuilder private var lead: some View {
        switch from {
        case .known(let domain, let relation):
            Text("\(Text(verbatim: domain).fontWeight(.bold).foregroundStyle(meadow.ink2)) · \(relation)")
        case .external(let domain):
            Text("External · \(Text(verbatim: domain).fontWeight(.bold).foregroundStyle(meadow.ink2))")
        case .unknown:
            Text("No sender")
        }
    }
}

/// The trust line's warning (`.trust.warn`): something a reader should know before answering, in rust.
struct TrustWarning: View {
    let text: String
    @Environment(\.meadow) private var meadow

    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            MeadowIconView(.alert, size: 15)
                .padding(.top, 2)
            Text(text)
                .lineSpacing(MeadowFace.ui.lineSpacing(size: 12.5, lineHeight: 1.5))
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .font(.meadow(.ui, 12.5, .semibold))
        .foregroundStyle(meadow.rust)
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .background(meadow.rustWash, in: RoundedRectangle(cornerRadius: 10))
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isStaticText)
    }
}

/// One message read in the pane: its head, then its content (`.msg`).
struct MessageArticle: View {
    let core: Core
    let copy: MailCopy
    let opened: API.MessageOpened
    let context: ReaderContext
    let prefs: ReadingPrefs
    let mine: Set<String>
    var when: String?
    var account: Color?

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            MessageHead(opened: opened, when: when, account: account, mine: mine)
            MessageContent(core: core, copy: copy, opened: opened, context: context, prefs: prefs, mine: mine)
        }
        .padding(.top, 4)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Message from \(opened.fromName ?? opened.fromAddr ?? "")")
    }
}

/// An earlier message of the conversation (`.earlier`): one line, its sender, what it says and when, which opens in
/// place to the whole message, and closes again.
struct EarlierMessage: View {
    let core: Core
    let model: ConversationModel
    let member: API.ThreadMessage
    let row: API.FolderRow?
    let prefs: ReadingPrefs
    let mine: Set<String>
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var open = false
    @State private var details = false
    @State private var opened: API.MessageOpened?
    @State private var problem: String?
    @Environment(\.meadow) private var meadow

    private var copy: MailCopy { MailCopy(member, account: model.account) }
    private var name: String { member.fromName.flatMap { $0.isEmpty ? nil : $0 } ?? member.fromAddr ?? "" }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 0) {
                Button {
                    withAnimation(reduceMotion ? nil : .easeInOut(duration: 0.16)) { open.toggle() }
                } label: { line }
                    .buttonStyle(.plain)
                    .accessibilityValue(open ? "Open" : "Closed")
                    .accessibilityHint(open ? "Closes this message" : "Opens this message")
                if open, opened != nil {
                    MessageDetailsButton(expanded: $details).padding(.trailing, 8)
                }
            }
            if open, details, let opened {
                MessageEnvelope(opened: opened).padding(.horizontal, 8).transition(.opacity)
            }
            if open {
                Group {
                    if let opened {
                        MessageContent(core: core, copy: copy, opened: opened,
                                       context: ReaderContext(core: core, copy: copy, opened: opened, row: row,
                                                              conversation: (model.id, model.account)),
                                       prefs: prefs, mine: mine)
                    } else if let problem {
                        Text(problem).font(.meadow(.ui, 13)).foregroundStyle(meadow.ink3).padding(.top, 8)
                    } else {
                        Fetching(whole: false)
                    }
                }
                .padding(.horizontal, 10)
                .padding(.bottom, 12)
            }
        }
        .background(meadow.paperRaised, in: RoundedRectangle(cornerRadius: 12))
        .overlay { RoundedRectangle(cornerRadius: 12).strokeBorder(meadow.line, lineWidth: 1) }
        .task(id: open) {
            guard open else { return }
            await model.markRead(member)
            if opened == nil { await load() }
        }
    }

    /// The line (`.earlier button`): avatar, name, what it says, when.
    private var line: some View {
        HStack(spacing: 10) {
            MeadowAvatar(name: name, size: .small)
            Text(name)
                .font(.meadow(.ui, 13, .bold))
                .foregroundStyle(meadow.ink)
                .lineLimit(1)
                .layoutPriority(1)
            Text(open ? "" : member.snippet)
                .font(.meadow(.ui, 13))
                .foregroundStyle(meadow.ink2)
                .lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .leading)
            Text(verbatim: member.when)
                .font(.meadow(.ui, 12))
                .foregroundStyle(meadow.ink3)
                .lineLimit(1)
                .fixedSize()
            MeadowIconView(open ? .up : .down, size: 12)
                .foregroundStyle(meadow.ink3)
                .accessibilityHidden(true)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
        .frame(minHeight: 40)
        .contentShape(Rectangle())
    }

    private func load() async {
        do {
            switch try await model.body(member) {
            case .messageOpened(let read): opened = read
            case .prefetched: problem = String(localized: "Couldn’t load.")
            }
        } catch {
            problem = said(error)
        }
    }
}
#endif
