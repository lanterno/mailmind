import SwiftUI

/// Short, on-demand instructions attached to the feature they describe.
enum FeatureGuide: String, CaseIterable {
    case brief, gate, ask, plan, writing, week, commitments, summary, extraction

    var title: LocalizedStringKey {
        switch self {
        case .brief: "How your brief works"
        case .gate: "How the gate works"
        case .ask: "Ask your mail"
        case .plan: "Preview a bulk action"
        case .writing: "Writing with AI"
        case .week: "Your weekly review"
        case .commitments: "Working with commitments"
        case .summary: "Reading a summary"
        case .extraction: "Find dates and tasks"
        }
    }

    var explanation: LocalizedStringKey {
        switch self {
        case .brief: "Your AI provider uses inbox summaries to write an overview of the day. Select a linked phrase to open the message behind it."
        case .gate: "Let in saves a rule that keeps this sender’s mail in your inbox. Screen out saves a rule that keeps it out."
        case .ask: "MailMind finds messages that match your question and sends excerpts to your selected AI provider. Open a numbered source to read the original."
        case .plan:
            #if os(macOS)
            "Describe an action and the mail it applies to, such as “archive newsletters older than a week.” Press Return to see a preview."
            #else
            "Describe an action and the mail it applies to, such as “archive newsletters older than a week.”"
            #endif
        case .writing: "Rewrite sends your selected words to your AI provider. With no selection, it rewrites the whole body. Undo restores the previous wording."
        case .week: "Your AI provider brings together the past week’s mail, meetings and follow-ups. Open an item to return to its original message."
        case .commitments: "Your tasks are items you confirmed from mail. The “From your mail” list shows actions the AI identified in messages."
        case .summary: "The summary gives you the main points and a suggested next step. Its source line tells you whether it covers one message or a conversation."
        case .extraction: "MailMind looks for proposed events and dated tasks in this message. Check the wording and dates before adding an item."
        }
    }

    var nextStep: LocalizedStringKey {
        switch self {
        case .brief: "Use the counts below the brief to jump to a group. Refresh asks your provider to write a new brief."
        case .gate: "Decide later moves the sender to the end of the queue. You can change a saved decision in Curate › Rules."
        case .ask: "Try a specific name, date or subject. Asking a question leaves your mail as it is."
        case .plan: "Check the matching filter, count and sample messages. Choose the action in the preview to apply it."
        case .writing: "When replying, Draft reply uses the conversation to suggest a response. Review and edit it before sending."
        case .week: "Write again refreshes the review with your AI provider."
        case .commitments: "Open the original to see the request. For an action under “From your mail,” Done archives the message and Later snoozes it until tomorrow."
        case .summary: "Open the original for the sender’s exact words. If the thread has grown, you can ask for a fresh summary."
        case .extraction: "You choose each event or task individually. Dismiss skips a suggestion."
        }
    }
}

/// Both Apple presentations use the same help text and reading order.
struct GuideInstructions: View {
    let guide: FeatureGuide
    var body: some View {
        Text(guide.explanation)
        Text(guide.nextStep)
    }
}

#if os(macOS)
struct FeatureHelp: View {
    let guide: FeatureGuide
    var labeled = false
    @State private var showing = false

    init(_ guide: FeatureGuide, labeled: Bool = false) {
        self.guide = guide
        self.labeled = labeled
    }

    var body: some View {
        Button { showing.toggle() } label: {
            MeadowIconView(.question, size: 16)
            if labeled { Text("How it works") }
        }
        .meadowButton(.quiet, small: true, icon: !labeled)
        .accessibilityLabel(Text(guide.title))
        .accessibilityIdentifier("feature-help-" + guide.rawValue)
        .help(Text(guide.title))
        .popover(isPresented: $showing) {
            FeatureGuideCard(guide: guide)
        }
    }
}

struct FeatureGuideCard: View {
    let guide: FeatureGuide
    @Environment(\.meadow) private var meadow

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(guide.title)
                .font(.meadow(.display, 19, .semibold))
                .foregroundStyle(meadow.ink)
                .accessibilityAddTraits(.isHeader)
            GuideInstructions(guide: guide)
        }
        .font(.meadow(.ui, 14))
        .foregroundStyle(meadow.ink2)
        .lineSpacing(3)
        .fixedSize(horizontal: false, vertical: true)
        .padding(18)
        .frame(width: 318, alignment: .leading)
        .background(meadow.paperRaised)
    }
}
#endif
