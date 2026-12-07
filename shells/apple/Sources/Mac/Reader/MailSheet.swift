import CoreGraphics

/// A mail its sender laid out (the core's `designed`: a receipt, a newsletter), as every Apple reader shows it: on a
/// white sheet of its own in every light, in its own colours and type, with a browser's plain defaults under what it
/// doesn't say. The Mac's reader (`MailLook`) and the iPhone and iPad's take it from here.
enum MailSheet {
    /// The widest a designed mail's sheet grows: it takes the pane's width, as a mail app gives a mail its window,
    /// whatever a letter's lines are set to. Most are laid out 600 to 700 points wide and stand in its middle; one
    /// that follows its frame's width stops here.
    static let measure: CGFloat = 1040

    /// A remote image held back has no source, and WebKit draws one with a size as an empty bordered box. It shows
    /// as its words alone, small and grey, or as nothing when it has none (a tracker's pixel). WebKit strokes that
    /// box's edge itself, which no border rule reaches, so the edge is clipped away.
    static let heldImages = "img:not([src]){width:auto!important;height:auto!important;min-width:0!important;"
        + "min-height:0!important;border:0!important;outline:0!important;padding:0!important;clip-path:inset(1px);"
        + #"font:12px/1.4 -apple-system,BlinkMacSystemFont,"Helvetica Neue",Arial,sans-serif;color:#8a8a8a}"#

    /// What a designed mail is set in where it says nothing: the system's face at a browser's reading size, as the
    /// page sets rich mail, so its own sizes and spacing come out as its sender saw them.
    static let type = #"font:15px/1.5 -apple-system,BlinkMacSystemFont,"Helvetica Neue",Arial,sans-serif"#

    /// The sheet's look. Its own margin is padding, which a mail that fills its page sets to none, so a frame
    /// measured to its content adds nothing for it.
    static let css = "html{background:#ffffff}body{margin:0;padding:16px;\(type);color:#1a1a1a;"
        + "overflow-wrap:break-word;display:flow-root}a{color:#0b66c3}"
        + "img{max-width:100%;height:auto;max-height:8000px}table{max-width:100%}" + heldImages
        + "blockquote{border-left:3px solid #ccc;margin:0 0 0 4px;padding-left:12px;color:#555}"

    // MARK: On iPhone and iPad

    /// The viewport the screen's width sets: a mail laid out wider is drawn smaller to fit it (`FrameFit`).
    static let viewport = #"<meta name="viewport" content="width=device-width,initial-scale=1">"#

    /// A letter's look on iPhone and iPad: the system's face at the size iOS reads at, on white as the sender saw
    /// it, its lines held to a reading measure in the middle of a wide screen.
    static let letter = "html{background:#ffffff}body{margin:0 auto;padding:16px;max-width:40em;"
        + #"font:17px/1.5 -apple-system,BlinkMacSystemFont,"Helvetica Neue",Arial,sans-serif;color:#1a1a1a;"#
        + "overflow-wrap:break-word;display:flow-root}a{color:#0b66c3}"
        + "img{max-width:100%;height:auto;max-height:8000px}table{max-width:100%}" + heldImages
        + "blockquote{border-left:3px solid #ccc;margin:0 0 0 4px;padding-left:12px;color:#555}"

    /// A rich mail's look on iPhone and iPad: a designed one on its sheet, which takes the screen's width up to the
    /// sheet's measure, wider than a letter's lines; a letter as `letter` sets it.
    static func phone(designed: Bool) -> String {
        designed ? css + "body{max-width:\(Int(measure))px;margin:0 auto}" : letter
    }

    /// The core's document of a rich mail as the iPhone and iPad reader loads it: the viewport, then the look, in
    /// its head, ahead of the mail's own style. The style is ours, never the mail's, and the document's policy
    /// allows an inline style. A document with no head (a refusal the core wrote otherwise) is left as it is.
    static func phoneDocument(_ document: String, designed: Bool) -> String {
        guard let open = document.range(of: "<head>"), let close = document.range(of: "</head>"),
              open.upperBound <= close.lowerBound else { return document }
        return String(document[..<open.upperBound]) + viewport + String(document[open.upperBound..<close.lowerBound])
            + "<style>\(phone(designed: designed))</style>" + String(document[close.lowerBound...])
    }
}
