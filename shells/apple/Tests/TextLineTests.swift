import AppKit
import XCTest

/// A snippet's line, set only as far as its room goes, reads as the whole of it cut there would.
@MainActor
final class TextLineTests: XCTestCase {
    private static let snippets = [
        "The minutes of Tuesday's meeting are in the shared folder, with the figures Sam asked for on the last page. ",
        "illicit filigree, little lilies; ill-lit tiles till initial titillation fills it. ",
        "WWW MMM WOMBAT WAGONS HAMMER MAMMOTH SWAMP ROOMS. ",
        "明日の会議の資料を共有フォルダに置きました。ご確認ください。",
        "وضعت محاضر اجتماع الثلاثاء في المجلد المشترك مع الأرقام المطلوبة. ",
        "First line\nsecond line\r\nthird 🏔️ line 👩‍👩‍👧 of a note. ",
    ].map { String(String(repeating: $0, count: 10).prefix(200)) }

    func testASnippetSetAsFarAsItShowsReadsAsTheWholeOfItCut() {
        for snippet in Self.snippets {
            for room in [40, 173.5, 330, 508] as [CGFloat] {
                let whole = TextLine(TextLine.cut(TextLine(snippet, RowFaces.preview).line, to: room))
                let fitted = TextLine.fitting(snippet, RowFaces.preview, room: room)
                XCTAssertEqual(CTLineGetGlyphCount(fitted.line), CTLineGetGlyphCount(whole.line), "\(room): \(snippet)")
                XCTAssertEqual(fitted.width, whole.width, accuracy: 1, "\(room): \(snippet)")
                XCTAssertLessThanOrEqual(fitted.width, ceil(room), "\(room): \(snippet)")
            }
        }
    }

    func testASnippetThatFitsIsSetWhole() {
        let short = "See you at noon."
        let line = TextLine.fitting(short, RowFaces.preview, room: 330)
        XCTAssertEqual(CTLineGetStringRange(line.line).length, (short as NSString).length)
        XCTAssertEqual(line.width, TextLine(short, RowFaces.preview).width)
        XCTAssertEqual(TextLine.fitting("", RowFaces.preview, room: 330).width, 0)
    }

    /// A row draws many times at one width, as the pointer passes and the row is chosen: its snippet is cut once.
    func testARowsSnippetIsCutOnceForItsWidth() {
        let snippet = CutLine(Self.snippets[0], RowFaces.preview)
        let first = snippet.line(in: 330).line
        XCTAssertTrue(snippet.line(in: 330).line === first)
        let wider = snippet.line(in: 400)
        XCTAssertFalse(wider.line === first)
        XCTAssertGreaterThan(wider.width, 330, "a wider list shows more of it")
    }
}
