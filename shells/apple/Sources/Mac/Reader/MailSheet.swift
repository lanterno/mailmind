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
    /// box's edge itself, which no border rule reaches, so the edge is clipped away. The width and height a mail gives
    /// an image are its shape too, which a size of its own would keep: a tracker's pixel, one by one, filled the
    /// mail's width and as much of its height.
    static let heldImages = "img:not([src]){width:auto!important;height:auto!important;aspect-ratio:auto!important;"
        + "min-width:0!important;min-height:0!important;border:0!important;outline:0!important;padding:0!important;"
        + "clip-path:inset(1px);"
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

    /// The viewport a mail is laid out in: the screen's width, or `laidOut`, the width a mail was found laid out at
    /// where that is wider than the screen (`phoneWidth`). WebKit lays the page out that wide and draws the whole of
    /// it smaller to fit the screen, as it does a page made for a computer, its type with the rest. The page's zoom,
    /// which the Mac draws such a mail smaller with (`FrameFit`), can't do that on iPhone: WebKit's text autosizing
    /// counts the zoomed page as wider than the screen and enlarges the text of its wide blocks (a receipt's
    /// paragraphs and item cells came out half as large again as the rest, their lines run into each other), and
    /// turning autosizing off (`ownSizes`) leaves the text at its full size in boxes drawn smaller.
    static func viewport(laidOut: CGFloat?) -> String {
        let width = laidOut.map { String(Int($0.rounded(.up))) } ?? "device-width,initial-scale=1"
        return #"<meta name="viewport" content="width="# + width + #"">"#
    }

    /// The width the iPhone and iPad reader lays a mail out at, on a screen `frame` points wide: the screen's own
    /// (nil), or the width the mail was `measured` laid out at in it where that is wider, so it shows whole. That is
    /// at most what fits the screen at half its size (`FrameFit.least`), and what goes past it is scrolled to. A
    /// mail found wider before (`laidOut`, the width it was measured at) keeps that width, as WebKit fits it to a new
    /// width of the screen itself, held to the same half size on a narrower screen, until the screen is wide enough
    /// to show it at its size, where it takes the screen's again.
    static func phoneWidth(frame: CGFloat, laidOut: CGFloat?, measured: CGFloat?) -> CGFloat? {
        guard frame > 0 else { return laidOut }
        guard let wide = laidOut ?? measured, wide > frame + 1 else { return nil }
        return min(wide, (frame / FrameFit.least).rounded(.down))
    }

    /// How far down a mail the reader is, as a share of its `height`: what a new load of it at another width keeps.
    /// `offset` is the scroll view's, which starts at minus `inset`, the space over the mail.
    static func place(offset: CGFloat, inset: CGFloat, height: CGFloat) -> CGFloat {
        height > 0 ? min(1, max(0, (offset + inset) / height)) : 0
    }

    /// The scroll view's offset that shows the mail at `place` (`place(offset:inset:height:)`) once it is `height`
    /// high, `visible` of it shown under an `inset`: never past its end.
    static func offset(place: CGFloat, height: CGFloat, visible: CGFloat, inset: CGFloat) -> CGFloat {
        min(max(0, height - visible), max(0, place * height)) - inset
    }

    /// The mail's type at the sizes it gives, which WebKit's text autosizing on iPhone would otherwise enlarge where
    /// a mail is drawn smaller to fit the screen: the page is drawn smaller as a whole, and its type keeps its
    /// proportions.
    static let ownSizes = "html{-webkit-text-size-adjust:100%;text-size-adjust:100%}"

    /// A letter's look on iPhone and iPad: the system's face at the size iOS reads at, on white as the sender saw
    /// it, its lines held to a reading measure in the middle of a wide screen.
    static let letter = "html{background:#ffffff}body{margin:0 auto;padding:16px;max-width:40em;"
        + #"font:17px/1.5 -apple-system,BlinkMacSystemFont,"Helvetica Neue",Arial,sans-serif;color:#1a1a1a;"#
        + "overflow-wrap:break-word;display:flow-root}a{color:#0b66c3}"
        + "img{max-width:100%;height:auto;max-height:8000px}table{max-width:100%}" + heldImages
        + "blockquote{border-left:3px solid #ccc;margin:0 0 0 4px;padding-left:12px;color:#555}"

    /// A rich mail's look on iPhone and iPad: a designed one on its sheet, which takes the screen's width up to the
    /// sheet's measure, wider than a letter's lines; a letter as `letter` sets it. Neither has its type enlarged.
    static func phone(designed: Bool) -> String {
        (designed ? css + "body{max-width:\(Int(measure))px;margin:0 auto}" : letter) + ownSizes
    }

    /// The core's document of a rich mail as the iPhone and iPad reader loads it: the viewport, at `laidOut`'s
    /// width where the mail is wider than the screen (`phoneWidth`), then the look, in its head, ahead of the mail's
    /// own style. The style is ours, never the mail's, and the document's policy allows an inline style. A document
    /// with no head (a refusal the core wrote otherwise) is left as it is.
    static func phoneDocument(_ document: String, designed: Bool, laidOut: CGFloat? = nil) -> String {
        guard let open = document.range(of: "<head>"), let close = document.range(of: "</head>"),
              open.upperBound <= close.lowerBound else { return document }
        return String(document[..<open.upperBound]) + viewport(laidOut: laidOut)
            + String(document[open.upperBound..<close.lowerBound])
            + "<style>\(phone(designed: designed))</style>" + String(document[close.lowerBound...])
    }
}
