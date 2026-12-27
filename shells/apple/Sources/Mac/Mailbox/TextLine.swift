#if os(macOS)
import AppKit
import CoreText

/// One line of text, set once when its row is shown and cut short with an ellipsis when it is too wide. Its colour is
/// taken from the context when it draws, so one line serves every state of its row.
@MainActor
struct TextLine {
    let line: CTLine
    let width: CGFloat

    init(_ text: String, _ font: NSFont, kern: CGFloat = 0) {
        var attributes: [NSAttributedString.Key: Any] = [
            .font: font,
            NSAttributedString.Key(kCTForegroundColorFromContextAttributeName as String): true,
        ]
        if kern != 0 { attributes[.kern] = kern }
        line = CTLineCreateWithAttributedString(NSAttributedString(string: Self.flat(text), attributes: attributes))
        width = ceil(CTLineGetTypographicBounds(line, nil, nil, nil))
    }

    /// A line already set, as a summary's lines are.
    init(_ line: CTLine) {
        self.line = line
        width = ceil(CTLineGetTypographicBounds(line, nil, nil, nil))
    }

    /// One line: a subject or a snippet with a line break in it is drawn on one.
    static func flat(_ text: String) -> String {
        text.replacingOccurrences(of: "\n", with: " ").replacingOccurrences(of: "\r", with: " ")
    }

    /// `text` in at most `lines` lines `width` wide, the last ending in an ellipsis after its last whole word when
    /// there is more (`-webkit-line-clamp`).
    static func clamp(_ text: NSAttributedString, width: CGFloat, lines count: Int) -> [CTLine] {
        let setter = CTTypesetterCreateWithAttributedString(text)
        var lines: [CTLine] = []
        var start = 0
        while start < text.length, lines.count < count {
            let fits = max(CTTypesetterSuggestLineBreak(setter, start, Double(width)), 1)
            guard lines.count == count - 1, start + fits < text.length else {
                lines.append(CTTypesetterCreateLine(setter, CFRange(location: start, length: fits)))
                start += fits
                continue
            }
            // The last line, with more after it: the words that fit beside an ellipsis, then the ellipsis.
            let ellipsis = NSAttributedString(string: "\u{2026}",
                                              attributes: text.attributes(at: start, effectiveRange: nil))
            let room = width - CTLineGetTypographicBounds(CTLineCreateWithAttributedString(ellipsis), nil, nil, nil)
            let words = max(CTTypesetterSuggestLineBreak(setter, start, Double(room)), 1)
            let kept = NSMutableAttributedString(attributedString: text.attributedSubstring(
                from: NSRange(location: start, length: words)))
            while kept.string.last?.isWhitespace == true {
                kept.deleteCharacters(in: NSRange(location: kept.length - 1, length: 1))
            }
            kept.append(ellipsis)
            lines.append(cut(CTLineCreateWithAttributedString(kept), to: width))
            start = text.length
        }
        return lines
    }

    /// `text` in one line at most `room` wide, ending in an ellipsis when there is more. No more of it is set than that
    /// takes: as many letters as would fill the room were they narrow, and twice as many while those leave some of it.
    static func fitting(_ text: String, _ font: NSFont, room: CGFloat) -> TextLine {
        var letters = Int(max(room, 0) / (font.pointSize * 0.45)) + 1
        while true {
            let start = text.prefix(letters)
            let line = TextLine(String(start), font)
            if line.width > room { return TextLine(cut(line.line, to: room)) }
            if start.endIndex == text.endIndex { return line }
            letters *= 2
        }
    }

    /// `line` cut to `width` with an ellipsis, where it is wider.
    static func cut(_ line: CTLine, to width: CGFloat) -> CTLine {
        guard CTLineGetTypographicBounds(line, nil, nil, nil) > width else { return line }
        // The ellipsis takes the line's own face, so it sits on the line as its letters do.
        let runs = CTLineGetGlyphRuns(line) as? [CTRun] ?? []
        let attributes = runs.first.map { CTRunGetAttributes($0) as? [NSAttributedString.Key: Any] ?? [:] } ?? [:]
        let ellipsis = CTLineCreateWithAttributedString(NSAttributedString(string: "\u{2026}", attributes: attributes))
        return CTLineCreateTruncatedLine(line, Double(width), .end, ellipsis) ?? line
    }

    func draw(in context: CGContext, x: CGFloat, baseline: CGFloat, width available: CGFloat, color: NSColor,
              mirrored: (NSRect) -> NSRect) {
        guard available > 0 else { return }
        let shown = width > available ? Self.cut(line, to: available) : line
        let drawn = min(width, available)
        let origin = mirrored(NSRect(x: x, y: baseline, width: drawn, height: 0)).minX
        context.setFillColor(color.cgColor)
        context.textPosition = CGPoint(x: origin, y: baseline)
        CTLineDraw(shown, context)
    }
}

/// One line of a text that is mostly longer than its room, as a snippet of up to 200 letters is. It is set as it draws,
/// only as far as its room goes, and kept until the room changes: set whole, a snippet took longer than the other lines
/// of its row together.
@MainActor
final class CutLine {
    private let text: String
    private let font: NSFont
    private var fitted: (room: CGFloat, line: TextLine)?

    init(_ text: String, _ font: NSFont) {
        self.text = text
        self.font = font
    }

    /// The line as `room` shows it.
    func line(in room: CGFloat) -> TextLine {
        if let fitted, fitted.room == room { return fitted.line }
        let line = TextLine.fitting(text, font, room: room)
        fitted = (room, line)
        return line
    }

    func draw(in context: CGContext, x: CGFloat, baseline: CGFloat, width available: CGFloat, color: NSColor,
              mirrored: (NSRect) -> NSRect) {
        guard available > 0 else { return }
        line(in: available).draw(in: context, x: x, baseline: baseline, width: available, color: color,
                                 mirrored: mirrored)
    }
}
#endif
