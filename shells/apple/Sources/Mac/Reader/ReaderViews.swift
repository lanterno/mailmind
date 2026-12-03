#if os(macOS)
import AppKit
import SwiftUI

/// The reader's reading settings (Aa) as the server keeps them, with what each is with nothing said.
struct ReadingPrefs: Equatable {
    var width: API.ReadWidth = .medium
    var look = MailLook.Prefs()
    var conversations = true

    init() {}

    init(_ preferences: API.Preferences?) {
        guard let preferences else { return }
        width = preferences.readWidth
        look = MailLook.Prefs(colors: preferences.mailColors, font: preferences.readFont, size: preferences.readSize)
        conversations = preferences.conversations
    }
}

/// The messages whose remote images a person asked to see, for as long as MailMind is open: what the reader's frame
/// loads them with, wherever the message shows (the pane, a conversation, its own window), and what File › Print puts
/// on paper, so a ticket's code prints as it shows.
@MainActor
@Observable
final class ShownImages {
    static let shared = ShownImages()
    private var shown: Set<MailCopy> = []

    func contains(_ copy: MailCopy) -> Bool { shown.contains(copy) }

    func show(_ copy: MailCopy) { shown.insert(copy) }
}

/// The senders whose remote images always show, once a person has said so (`/api/sender/images`). The server keeps
/// them, and says of each message it opens whether its sender is one (`images_allowed`). What a person says in this
/// run is kept here beside it, since a message opened before they said it carries the older answer.
@MainActor
@Observable
final class ImageSenders {
    static let shared = ImageSenders()
    private var said: [String: Bool] = [:]

    /// An address as the list holds one, or nil for what isn't an address.
    static func key(_ address: String?) -> String? {
        let key = (address ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return key.contains("@") ? key : nil
    }

    /// Whether `opened`'s sender's images always show: what was said in this run, else what the server said as it
    /// opened the message.
    func always(_ opened: API.MessageOpened) -> Bool {
        guard let key = Self.key(opened.fromAddr) else { return false }
        return said[key] ?? opened.imagesAllowed
    }

    /// Have the server keep `address` (or let it go), and hold its answer for the messages already open.
    func set(_ address: String, allow: Bool, routes: any OverLimitRoutes) async throws {
        let answer = try await routes.post(API.Post.SenderImages.self,
                                           API.SenderImagesBody(address: address, allow: allow))
        said[answer.address] = answer.allow
        if let key = Self.key(address) { said[key] = answer.allow }
    }
}

/// What stands under a message's head, then the body, as the page's `MailContent` and Meadow's `.msg` order them:
/// the trust line (where it's from, that its frame is a sandbox, the remote images held back a click away), a Reply-To
/// that would take an answer elsewhere, the invite, the body on the pane's paper or its own sheet, and its files.
/// Asking for images, for this message or always for its sender, loads the frame again with them, and nothing else.
struct MessageContent: View {
    let core: Core
    let copy: MailCopy
    let opened: API.MessageOpened
    let context: ReaderContext
    /// The least the frame is before its content has measured.
    var minHeight: CGFloat = 400
    let prefs: ReadingPrefs
    let mine: Set<String>
    var shownImages = ShownImages.shared
    var imageSenders = ImageSenders.shared
    @State private var height: CGFloat?
    /// Why the choice for this sender's images couldn't be kept, in the server's words.
    @State private var imagesProblem: String?
    @Environment(\.meadow) private var meadow
    @Environment(\.meadowLight) private var light
    @Environment(\.linkHover) private var linkHover

    /// Whether this sender's images always show. Your own mail has no sender to say it of.
    private var always: Bool { imageSenders.always(opened) }
    private var images: Bool { shownImages.contains(copy) || always }
    /// The sender a person may say it of, where there is one.
    private var remembered: String? {
        MessageWords.isYours(opened, mine: mine) ? nil : ImageSenders.key(opened.fromAddr)
    }
    /// The remote images the mail has, as the server counts them with all held back.
    private var remote: Int { opened.blockedImages + opened.blockedCssUrls }
    /// Whether the mail was laid out by its sender, and is shown as they made it (`MailLook.isDesigned`).
    private var designed: Bool { opened.hasHtml && MailLook.isDesigned(opened.html) }
    private var senderDomain: String? {
        opened.fromAddr.flatMap { $0.split(separator: "@").last.map { String($0).lowercased() } }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            TrustLine(from: Self.from(opened, mine: mine),
                      images: .of(remote: remote, shown: images, always: always),
                      show: {
                          shownImages.show(copy)
                          height = nil
                      },
                      always: remembered.map { address in { allow in remember(address, allow) } },
                      sender: remembered)
                .padding(.top, 10)
            if let imagesProblem {
                TrustWarning(text: imagesProblem).padding(.top, 8)
            }
            if let note = ReplyGoesElsewhere.text(opened, mine: mine) {
                TrustWarning(text: note).padding(.top, 8)
            }
            if opened.isDraft == true, let item = Composing.shared.scheduledSend(draftId: opened.draftId) {
                ScheduledLine(copy: copy, item: item).padding(.top, 8)
            }
            ReaderCards(placement: .message, context: context)
            frame
                .padding(.top, 14)
            let files = AttachmentsRow.shown(opened.attachments)
            if !files.isEmpty {
                AttachmentsRow(core: core, copy: copy, files: files)
                    .padding(.top, 18)
            }
        }
    }

    /// Always show `address`'s images, or stop: the server keeps it, and the frame loads again as it now stands.
    private func remember(_ address: String, _ allow: Bool) {
        let senders = imageSenders, core = core
        Task {
            do {
                try await senders.set(address, allow: allow, routes: core)
                imagesProblem = nil
                height = nil
            } catch {
                imagesProblem = said(error)
            }
        }
    }

    /// Where the trust line says the mail is from: its sender, as the server's facts on them have it; for your own
    /// mail, the people it went to, of whom the server says nothing.
    static func from(_ opened: API.MessageOpened, mine: Set<String>) -> MessageWords.From {
        let side = MessageWords.otherSide(opened, mine: mine)
        return side.wentTo ? MessageWords.from(side.address, facts: nil)
            : MessageWords.from(opened.fromAddr, facts: opened.sender)
    }

    private var frame: some View {
        let look = ReaderPalette.look(html: opened.hasHtml, designed: designed, prefs: prefs.look, palette: meadow,
                                      dark: light.isDark)
        let url = ReaderModel.frameURL(copy, images: images)
        // A sheet of the mail's own has its margins inside the frame; mail on the pane's paper has none.
        let pad = look.pad
        let shown = height.map { $0 > 0 ? $0 + pad : minHeight + pad } ?? minHeight
        return Group {
            if let url {
                MailFrame(source: .core(core), url: url, look: look, html: opened.hasHtml,
                          title: "Email body — from \(opened.fromName ?? opened.fromAddr ?? "sender"): \(opened.subject ?? "(no subject)")",
                          open: { link in
                              LinkOpener.open(link, senderDomain: senderDomain, in: NSApp.keyWindow)
                          },
                          measured: { measured in
                              if abs((height ?? -1) - measured) >= 1 { height = measured }
                          },
                          hovered: { linkHover?.url = $0 })
                    .id("\(url.absoluteString)\n\(look.css)\n\(look.paper ?? "")")
                    .frame(height: min(shown, MailFrame.tallest))
                    .clipShape(RoundedRectangle(cornerRadius: look.sheet ? 12 : 0))
                    // A white sheet on Day's pale paper needs its edge drawn.
                    .overlay {
                        if look.sheet {
                            RoundedRectangle(cornerRadius: 12).strokeBorder(meadow.line, lineWidth: 1)
                                .allowsHitTesting(false)
                        }
                    }
            }
        }
    }
}

extension MailFrame {
    /// The tallest a frame grows to fit its content: past it, the frame scrolls its own.
    static let tallest: CGFloat = 50_000
}

/// A Reply-To that would take an answer out of the sender's organisation, said above the frame, where nothing in
/// the mail can draw over it.
enum ReplyGoesElsewhere {
    static func text(_ opened: API.MessageOpened, mine: Set<String>) -> String? {
        guard opened.isDraft != true, let redirect = Addresses.redirect(replyTo: opened.replyTo, sender: opened.fromAddr),
              !SendGuard.isMine(redirect.to, mine), !SendGuard.isMine(redirect.sender, mine),
              LinkRisk.leavesOrganisation(redirect.to, redirect.sender) else { return nil }
        return GuardWarning.redirect(to: redirect.to, sender: redirect.sender, block: .soft).line().text
    }
}

/// The quick replies, in the reply box under a message from a person you could answer: each opens the reply with
/// its line.
struct QuickReplies: View {
    let copy: MailCopy

    var body: some View {
        // The chips wrap onto more lines in a narrow reader, as the page's do.
        FlowLayout(spacing: 6) {
            ForEach(QuickReply.all, id: \.key) { quick in
                Button(quick.chip) { Task { await Composing.shared.quickReply(copy, quick) } }
                    .meadowButton(.quiet, small: true)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Quick replies")
    }
}

/// What a body says while it comes: the first open of an older message goes to the server, and can take a while.
struct Fetching: View {
    var whole = true
    @State private var slow = false
    @Environment(\.meadow) private var meadow

    var body: some View {
        VStack(spacing: 10) {
            ProgressView()
                .controlSize(.small)
            if slow {
                Text(whole ? "Still fetching from the server — the first open of an older message can take up to a minute."
                     : "Still fetching this message…")
                    .font(.meadow(.ui, 13))
                    .foregroundStyle(meadow.ink3)
                    .multilineTextAlignment(.center)
            }
        }
        .frame(maxWidth: .infinity, minHeight: 120)
        .task {
            try? await AppSeams.clock.sleep(for: .seconds(4))
            slow = true
        }
        .accessibilityLabel("Loading")
    }
}
/// Where the link the pointer is over in a body goes, while it is over one, for the status line at the foot of what
/// reads it: the reading pane, or a message's own window.
@MainActor
@Observable
final class LinkHover {
    var url: URL?

    /// The words the line says: a web address whole, a mail address as the address alone.
    static func words(_ url: URL) -> String {
        guard url.scheme?.lowercased() == "mailto" else { return url.absoluteString }
        let address = url.absoluteString.dropFirst("mailto:".count).split(separator: "?").first.map(String.init) ?? ""
        return address.removingPercentEncoding ?? address
    }
}

extension EnvironmentValues {
    /// What reads a body keeps its status line here; none where a body is drawn away from one.
    @Entry var linkHover: LinkHover?
}

extension View {
    /// A status line at the foot of this, as a Mac's browser keeps one: where the link the pointer is over in a body
    /// inside goes, before anything opens it.
    func linkStatusLine() -> some View {
        modifier(LinkStatusLine())
    }
}

private struct LinkStatusLine: ViewModifier {
    @State private var hover = LinkHover()

    func body(content: Content) -> some View {
        content
            .environment(\.linkHover, hover)
            .overlay(alignment: .bottomLeading) { LinkStatus(hover: hover) }
    }
}

/// The line itself: the address in the paper's raised face, a hairline round it, cut in its middle when long; nothing
/// while the pointer is over no link. VoiceOver reads a link where it stands, so the line is for the eye only.
struct LinkStatus: View {
    let hover: LinkHover
    @Environment(\.meadow) private var meadow

    var body: some View {
        if let url = hover.url {
            Text(verbatim: LinkHover.words(url))
                .font(.meadow(.ui, 12))
                .foregroundStyle(meadow.ink2)
                .lineLimit(1)
                .truncationMode(.middle)
                .padding(.horizontal, 10)
                .padding(.vertical, 5)
                .background(meadow.paperRaised, in: RoundedRectangle(cornerRadius: 8))
                .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(meadow.line))
                .frame(maxWidth: 560, alignment: .leading)
                .padding(10)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
        }
    }
}
#endif
