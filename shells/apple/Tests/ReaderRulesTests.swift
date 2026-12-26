import Foundation
import XCTest

/// A link's risk, as the page's `linkRisk.test.ts` holds it.
final class LinkRiskTests: XCTestCase {
    func testAPlainLinkAndAnythingThatIsntHTTPGoThrough() {
        XCTAssertNil(LinkRisk.risk(href: "https://guild.example.test/events", text: "our events", senderDomain: "guild.example.test"))
        XCTAssertNil(LinkRisk.risk(href: "mailto:bo@example.test", text: "write to Bo", senderDomain: nil))
        XCTAssertNil(LinkRisk.risk(href: "not a url", text: "x", senderDomain: nil))
    }

    func testPunycodeIsNamed() {
        XCTAssertTrue(LinkRisk.risk(href: "https://xn--pypal-4ve.example.test/", text: "pay", senderDomain: nil)?
            .contains("punycode") ?? false)
    }

    func testTextNamingAnotherDomain() throws {
        let said = try XCTUnwrap(LinkRisk.risk(href: "https://evil.example.test/", text: "bank.example.test", senderDomain: nil))
        XCTAssertTrue(said.contains("different domain (evil.example.test)"), said)
        XCTAssertTrue(said.contains("bank.example.test"), said)
        for href in ["https://evil.example.test/bank.example.org", "https://evil.example.test/?u=bank.example.org",
                     "https://bank.example.org.evil.test/"]
        {
            XCTAssertTrue(LinkRisk.risk(href: href, text: "bank.example.org", senderDomain: nil)?
                .contains("different domain") ?? false, "a name planted in a path, a query or a subdomain: \(href)")
        }
        XCTAssertNil(LinkRisk.risk(href: "https://tracker.example.test/r?to=https%3A%2F%2Fshop.example.org%2Fa",
                                   text: "shop.example.org", senderDomain: nil), "a redirector that really goes there")
        XCTAssertNil(LinkRisk.risk(href: "https://mail.shop.example.org/a", text: "shop.example.org", senderDomain: nil))
    }

    func testASignInLinkThatLeavesTheSendersDomain() {
        XCTAssertTrue(LinkRisk.risk(href: "https://other.example.org/x", text: "Verify your account",
                                    senderDomain: "bank.example.test")?.contains("unfamiliar domain") ?? false)
        XCTAssertNil(LinkRisk.risk(href: "https://www.bank.example.test/x", text: "Verify your account", senderDomain: "bank.example.test"))
        XCTAssertNil(LinkRisk.risk(href: "https://login.bank.example.test/x", text: "Verify your account",
                                   senderDomain: "mail.bank.example.test"))
        XCTAssertNil(LinkRisk.risk(href: "https://other.example.org/x", text: "Read more", senderDomain: "bank.example.test"))
        XCTAssertTrue(LinkRisk.risk(href: "https://login.evil.co.uk/", text: "Sign in", senderDomain: "bank.co.uk")?
            .contains("unfamiliar domain") ?? false)
        XCTAssertNil(LinkRisk.risk(href: "https://login.bank.co.uk/", text: "Sign in", senderDomain: "bank.co.uk"))
    }

    func testTheHostsOfALinkAndOfAnyURLInsideIt() {
        XCTAssertEqual(Set(LinkRisk.linkHosts("https://www.a.example.test/r?u=https%3A%2F%2Fb.example.test")),
                       ["a.example.test", "b.example.test"])
        XCTAssertEqual(Set(LinkRisk.linkHosts("https://a.example.test/%zz")), ["a.example.test"])
    }

    /// The domain an organisation registers, under a suffix of one label, of two under a country's own second level
    /// (co.uk, com.au) or a few others like it, and under example.test, where each fictional organisation has a name.
    func testRegistrableDomains() {
        let cases = [("example.test", "example.test"), ("mail.example.test", "mail.example.test"),
                     ("a.b.example.test", "b.example.test"), ("www.pellbank.example.test", "pellbank.example.test"),
                     ("bank.co.uk", "bank.co.uk"), ("mail.bank.co.uk", "bank.co.uk"), ("shop.com.au", "shop.com.au"),
                     ("www.shop.com.au", "shop.com.au"), ("station.police.uk", "station.police.uk"),
                     ("www.health.govt.nz", "health.govt.nz"), ("t.co", "t.co"), ("x.t.co", "t.co"), ("co.uk", "co.uk"),
                     ("MAIL.Example.Test", "mail.example.test"), ("guild.test", "guild.test"), ("a.guild.test", "guild.test")]
        for (host, domain) in cases { XCTAssertEqual(LinkRisk.registrable(host), domain, host) }
    }

    /// The name a link's words give is read whole, as a person reads it, less its www.: a link that goes there passes,
    /// however many labels the name and its suffix have; one that goes elsewhere is said with the name in full.
    func testTheNameInTheLinksWordsIsReadWhole() throws {
        let fine = [("https://www.pellbank.example.test/statement", "www.pellbank.example.test"),
                    ("https://pellbank.example.test/", "Sign in at www.pellbank.example.test to see it."),
                    ("https://pellbank.example.test/", "accounts.pellbank.example.test"),
                    ("https://www.bank.co.uk/", "www.bank.co.uk"), ("https://login.bank.co.uk/", "www.bank.co.uk"),
                    ("https://shop.com.au/cart", "Visit www.shop.com.au today")]
        for (href, text) in fine {
            XCTAssertNil(LinkRisk.risk(href: href, text: text, senderDomain: nil), "\(text) goes to \(href)")
        }
        let said = try XCTUnwrap(LinkRisk.risk(href: "https://pellbank-secure.example.test/login",
                                               text: "www.pellbank.example.test", senderDomain: nil))
        XCTAssertTrue(said.contains("than the link text suggests (pellbank.example.test)"), said)
        for href in ["https://evil.co.uk/", "https://bank.co.uk.evil.example.test/", "https://www.bank.co/"] {
            XCTAssertTrue(LinkRisk.risk(href: href, text: "www.bank.co.uk", senderDomain: nil)?
                .contains("different domain") ?? false, href)
        }
    }

    /// Each name under example.test is an organisation of its own, as each under co.uk is: a sign-in link to another
    /// is unfamiliar, and a Reply-To at another leaves the sender's.
    func testANameUnderExampleTestIsAnOrganisationOfItsOwn() {
        XCTAssertTrue(LinkRisk.risk(href: "https://pellbank-secure.example.test/login", text: "Sign in to your account",
                                    senderDomain: "pellbank.example.test")?.contains("unfamiliar domain") ?? false)
        XCTAssertNil(LinkRisk.risk(href: "https://login.pellbank.example.test/", text: "Sign in",
                                   senderDomain: "notices.pellbank.example.test"))
        XCTAssertTrue(LinkRisk.leavesOrganisation("desk@elsewhere.example.test", "bo@bank.example.test"))
        XCTAssertFalse(LinkRisk.leavesOrganisation("desk@help.bank.example.test", "bo@bank.example.test"))
    }

    func testLeavingTheOrganisation() {
        XCTAssertFalse(LinkRisk.leavesOrganisation("desk@bank.test", "ceo@bank.test"))
        XCTAssertFalse(LinkRisk.leavesOrganisation("desk@support.bank.test", "ceo@bank.test"))
        XCTAssertFalse(LinkRisk.leavesOrganisation("desk@support.bank.test", "ceo@mail.bank.test"))
        XCTAssertFalse(LinkRisk.leavesOrganisation("DESK@BANK.TEST", "ceo@bank.test"))
        XCTAssertTrue(LinkRisk.leavesOrganisation("desk@other.test", "ceo@bank.test"))
        XCTAssertTrue(LinkRisk.leavesOrganisation("desk@bank.test.other.test", "ceo@bank.test"))
        XCTAssertTrue(LinkRisk.leavesOrganisation("desk@evil.co.uk", "ceo@bank.co.uk"))
        XCTAssertFalse(LinkRisk.leavesOrganisation("desk@mail.bank.co.uk", "ceo@bank.co.uk"))
        XCTAssertFalse(LinkRisk.leavesOrganisation("", "ceo@bank.test"))
        XCTAssertFalse(LinkRisk.leavesOrganisation("desk@other.test", ""))
    }
}

/// A mail's look and its plain quote, as the page's `mailDoc.test.ts` holds them.
final class MailLookTests: XCTestCase {
    private let night = MailLook.Palette(ink: "#fff", background: "#111", link: "#9cf", quoteLine: "#555", quoteInk: "#aaa")

    private func look(html: Bool, colors: API.MailColors = .auto, font: API.ReadFont = .sans, size: API.ReadSize = .m,
                      dark: Bool = false) -> MailLook
    {
        MailLook.of(html: html, prefs: .init(colors: colors, font: font, size: size), darkAppearance: dark, dark: night)
    }

    /// A mail its sender laid out shows as they made it, in every light: a white sheet of its own, the system's face
    /// and a browser's sizes under what it doesn't say, its padding inside the frame's measure.
    func testADesignedMailIsAWhiteSheetInItsOwnTypeInEveryLight() {
        for dark in [false, true] {
            let sheet = MailLook.of(html: true, designed: true, prefs: .init(font: .serif, size: .xl),
                                    darkAppearance: dark, dark: night)
            XCTAssertTrue(sheet.sheet)
            XCTAssertFalse(sheet.inverted)
            XCTAssertFalse(sheet.readingFace, "never the reading face: the mail's own, or the system's")
            XCTAssertNil(sheet.paper)
            XCTAssertEqual(sheet.pad, 0, "its margin is padding, which the measure takes in")
            XCTAssertTrue(sheet.css.hasPrefix("html{background:#ffffff}body{margin:0;padding:16px;font:15px/1.5 -apple-system,"))
            XCTAssertTrue(sheet.css.contains("color:#1a1a1a;"))
        }
        // Asked to be dark, it is inverted as any rich mail is, still in its own type.
        let darkened = MailLook.of(html: true, designed: true, prefs: .init(colors: .dark), darkAppearance: true,
                                   dark: night)
        XCTAssertTrue(darkened.inverted)
        XCTAssertTrue(darkened.css.contains("font:15px/1.5 -apple-system,"))
        // Plain text is never designed, whatever is said of it.
        XCTAssertFalse(MailLook.of(html: false, designed: true, prefs: .init(), darkAppearance: false, dark: night).sheet)
        // A letter's margins are outside what the frame measures, a sheet's and the paper's.
        XCTAssertEqual(look(html: true, dark: true).pad, 30)
        XCTAssertEqual(look(html: true).pad, 4)
    }

    /// A remote image held back has no source. It shows as its words, never as an empty box of the size the mail
    /// gave it, in a designed mail and in a letter alike.
    func testAHeldImageIsItsWordsNotAnEmptyBox() {
        let designed = MailLook.of(html: true, designed: true, prefs: .init(), darkAppearance: false, dark: night)
        for css in [designed.css, look(html: true).css, look(html: true, dark: true).css] {
            XCTAssertTrue(css.contains("img:not([src]){width:auto!important;height:auto!important;"
                + "aspect-ratio:auto!important;"))
            XCTAssertTrue(css.contains("border:0!important;"))
        }
    }

    /// A mail laid out wider than its frame is drawn smaller to show whole, never larger than its size, and never
    /// so small it can't be read.
    func testHowMuchSmallerAWideMailIsDrawn() {
        XCTAssertEqual(FrameFit.zoom(frame: 520, laidOut: nil), 1)
        XCTAssertEqual(FrameFit.zoom(frame: 520, laidOut: 650), 0.8)
        XCTAssertEqual(FrameFit.zoom(frame: 800, laidOut: 650), 1, "a frame wide enough shows it at its size")
        XCTAssertEqual(FrameFit.zoom(frame: 200, laidOut: 1000), 0.5)
        XCTAssertEqual(FrameFit.zoom(frame: 0, laidOut: 650), 1)
        XCTAssertNil(FrameFit.width(["kind": "width", "value": "650"]))
        XCTAssertNil(FrameFit.width(["kind": "width", "value": 650, "more": 1]))
        XCTAssertNil(FrameFit.width(["kind": "height", "value": 650]))
        XCTAssertEqual(FrameFit.width(["kind": "width", "value": 650]), 650)
    }

    /// A mail fitted again and again, as each width step and each load fits it, keeps the zoom it settled at: one
    /// that follows its frame's width and sticks out past it by its padding at any width as much as one 1,000 wide.
    @MainActor func testAMailFittedAgainKeepsItsZoom() async {
        // The layout's width at a zoom, for a frame 760 points wide: the frame's own over the zoom, and what sticks out.
        func fits(_ laidOut: @escaping (CGFloat) -> CGFloat) async -> [CGFloat] {
            var zoom: CGFloat = 1, own: CGFloat?, zooms: [CGFloat] = []
            for _ in 0..<8 {
                own = await FrameFit.measured(frame: 760, zoom: zoom, own: own) { asked in
                    if let asked { zoom = asked }
                    return laidOut(760 / zoom)
                }
                zoom = FrameFit.zoom(frame: 760, laidOut: own)
                zooms.append(zoom)
            }
            return zooms
        }
        let following = await fits { $0 + 40 }
        XCTAssertEqual(following.first ?? 0, 760 / 800, accuracy: 0.001)
        XCTAssertEqual(Set(following).count, 1, "drawn no smaller at each fit: \(following)")
        let wide = await fits { max($0, 1_000) }
        XCTAssertEqual(Set(wide), [0.76])
        let fitting = await fits { $0 }
        XCTAssertEqual(Set(fitting), [1])
    }

    /// On iPhone and iPad, a mail its sender laid out is a white sheet in its own type that takes the screen's
    /// width, up to the Mac's widest; a letter reads in the system's face at iOS's size, at a reading measure. The
    /// look goes in the head, after the viewport and ahead of anything the mail styles itself.
    func testTheIPhoneAndIPadReaderShowsADesignedMailOnItsSheetAndALetterAtItsMeasure() {
        let document = "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><base target=\"_blank\">"
            + "</head><body><style>td{color:#123}</style><table width=\"600\"></table></body></html>"
        let designed = MailSheet.phoneDocument(document, designed: true)
        XCTAssertTrue(designed.hasPrefix("<!doctype html><html lang=\"en\"><head>"
            + #"<meta name="viewport" content="width=device-width,initial-scale=1">"#))
        XCTAssertTrue(designed.contains("<base target=\"_blank\"><style>" + MailSheet.css))
        XCTAssertTrue(designed.contains("body{max-width:1040px;margin:0 auto}" + MailSheet.ownSizes
            + "</style></head><body><style>td{"))
        XCTAssertTrue(designed.contains("html{background:#ffffff}") && designed.contains("font:15px/1.5 -apple-system"))
        let letter = MailSheet.phoneDocument(document, designed: false)
        XCTAssertTrue(letter.contains("<style>" + MailSheet.letter + MailSheet.ownSizes + "</style></head>"))
        XCTAssertTrue(letter.contains("max-width:40em") && letter.contains("font:17px/1.5"))
        XCTAssertFalse(letter.contains("1040px"))
        // A document with no head is left as the core wrote it.
        XCTAssertEqual(MailSheet.phoneDocument("Not found", designed: true), "Not found")
        // The Mac's sheet is the same sheet.
        let mac = MailLook.of(html: true, designed: true, prefs: .init(), darkAppearance: true, dark: night)
        XCTAssertTrue(mac.css.hasPrefix(MailSheet.css))
    }

    /// On iPhone and iPad, a mail found laid out wider than the screen is laid out again at its own width, which
    /// WebKit draws smaller to fit, its type with the rest: the page's zoom, as the Mac draws one smaller, left the
    /// type of a receipt's wide cells enlarged by iOS's text autosizing, and with autosizing off left all of it at
    /// full size in boxes drawn smaller. Neither look lets iOS enlarge the type.
    func testTheIPhoneAndIPadReaderLaysAWideMailOutAtItsOwnWidthAndKeepsItsType() {
        let document = #"<!doctype html><html lang="en"><head><meta charset="utf-8"></head><body></body></html>"#
        let wide = MailSheet.phoneDocument(document, designed: true, laidOut: 615.5)
        XCTAssertTrue(wide.hasPrefix(#"<!doctype html><html lang="en"><head><meta name="viewport" content="width=616">"#))
        XCTAssertFalse(wide.contains("device-width"), "laid out at its own width, not the screen's")
        for look in [wide, MailSheet.phoneDocument(document, designed: false)] {
            XCTAssertTrue(look.contains("html{-webkit-text-size-adjust:100%;text-size-adjust:100%}</style>"))
        }

        // A mail wider than the screen is laid out at its width, at most what fits at half the size.
        XCTAssertEqual(MailSheet.phoneWidth(frame: 402, laidOut: nil, measured: 616), 616)
        XCTAssertEqual(MailSheet.phoneWidth(frame: 402, laidOut: nil, measured: 1_200), 804)
        XCTAssertNil(MailSheet.phoneWidth(frame: 402, laidOut: nil, measured: 402.5), "one that fits keeps the screen's")
        XCTAssertNil(MailSheet.phoneWidth(frame: 402, laidOut: nil, measured: nil))
        // Laid out at its own width, it keeps it as the screen turns, until the screen shows it at its size.
        XCTAssertEqual(MailSheet.phoneWidth(frame: 454, laidOut: 616, measured: nil), 616)
        XCTAssertNil(MailSheet.phoneWidth(frame: 750, laidOut: 616, measured: nil))
        // A screen narrowed past half its size holds it there, and widened again lays it out at its own width.
        XCTAssertEqual(MailSheet.phoneWidth(frame: 420, laidOut: 1_100, measured: nil), 840)
        XCTAssertEqual(MailSheet.phoneWidth(frame: 700, laidOut: 1_100, measured: nil), 1_100)
        XCTAssertEqual(MailSheet.phoneWidth(frame: 0, laidOut: 616, measured: nil), 616, "a frame not laid out yet")
    }

    func testAMailLoadedAgainAtAnotherWidthKeepsHowFarDownTheReaderWas() {
        // Half way down a mail 4,000 high under a bar 100 high, its offset starting at minus the bar's height.
        let place = MailSheet.place(offset: 1_900, inset: 100, height: 4_000)
        XCTAssertEqual(place, 0.5)
        XCTAssertEqual(MailSheet.place(offset: -100, inset: 100, height: 4_000), 0, "at the top")
        XCTAssertEqual(MailSheet.place(offset: 0, inset: 0, height: 0), 0, "nothing laid out yet")
        // Laid out wider it is drawn smaller, 2,600 high: half way down that.
        XCTAssertEqual(MailSheet.offset(place: place, height: 2_600, visible: 700, inset: 100), 1_200)
        // Never past its end, and a mail shorter than the screen stays at its top.
        XCTAssertEqual(MailSheet.offset(place: 0.9, height: 1_000, visible: 700, inset: 100), 200)
        XCTAssertEqual(MailSheet.offset(place: 0.5, height: 500, visible: 700, inset: 100), -100)
    }

    func testRichMailIsDarkenedByInvertingItAndMediaBack() {
        let dark = look(html: true, colors: .dark)
        XCTAssertTrue(dark.inverted)
        XCTAssertTrue(dark.css.contains("body img,body picture,body video"))
        XCTAssertTrue(dark.css.contains("html{background:#111}"))
    }

    func testRichMailKeepsItsOwnColorsOnAutoInEitherAppearance() {
        XCTAssertFalse(look(html: true).inverted)
        XCTAssertFalse(look(html: true, dark: true).inverted)
        XCTAssertFalse(look(html: true, colors: .original, dark: true).inverted)
    }

    func testPlainTextTakesTheAppsColorsAndIsNeverInverted() {
        let atNight = look(html: false, dark: true)
        XCTAssertFalse(atNight.inverted)
        XCTAssertTrue(atNight.css.contains("html{background:transparent}body{margin:0px;"), "on the pane's paper")
        XCTAssertTrue(atNight.css.contains("color:#fff;"))
        XCTAssertFalse(atNight.sheet)
        let byDay = look(html: false)
        XCTAssertTrue(byDay.css.contains("html{background:transparent}"))
        XCTAssertTrue(byDay.css.contains("color:#24221E;"))
        let darkInDaylight = look(html: false, colors: .dark)
        XCTAssertTrue(darkInDaylight.sheet, "darker than the light: a sheet of its own")
        XCTAssertTrue(darkInDaylight.css.contains("html{background:#111}body{margin:14px;"))
        XCTAssertTrue(darkInDaylight.css.contains("color:#fff;"))
        XCTAssertTrue(darkInDaylight.css.contains("a{color:#9cf}"))
        XCTAssertTrue(darkInDaylight.css.contains("border-left:2px solid #555"))
        let lightAtNight = look(html: false, colors: .original, dark: true)
        XCTAssertTrue(lightAtNight.sheet, "lighter than the night: a sheet of its own")
        XCTAssertTrue(lightAtNight.css.contains("html{background:#FFFDF8}"))
        XCTAssertTrue(lightAtNight.css.contains("color:#24221E;"))
    }

    func testPlainTextIsSetByTheReadingSettingsAndRichMailKeepsItsType() {
        XCTAssertTrue(look(html: false, font: .mono, size: .xl).css.contains("font:21px/1.55 ui-monospace"))
        XCTAssertTrue(look(html: false, size: .m).css.contains("font:17px/1.6 \"MailMind Read\""))
        XCTAssertTrue(look(html: false, font: .serif, size: .s).css.contains("font:15px/1.65 \"Iowan Old Style\""))
        let rich = look(html: true, font: .mono, size: .xl)
        XCTAssertFalse(rich.css.contains("monospace"))
        XCTAssertTrue(rich.css.contains("body{margin:0px;font:17px/1.72 \"MailMind Read\""),
                      "where it sets no type of its own, the reading face at the size with nothing said")
        XCTAssertFalse(rich.sheet)
    }

    func testRichMailInItsOwnColoursAtNightIsAWhiteSheet() {
        let rich = look(html: true, colors: .original, dark: true)
        XCTAssertTrue(rich.sheet)
        XCTAssertFalse(rich.inverted)
        XCTAssertTrue(rich.css.contains("html{background:#ffffff}"))
    }

    func testTheReadingFaceGoesInOnlyWhereTheTextIsSetInIt() {
        let document = "<html><head></head><body></body></html>"
        XCTAssertTrue(look(html: false).readingFace)
        XCTAssertTrue(look(html: true, font: .serif).readingFace)
        XCTAssertFalse(look(html: false, font: .serif).readingFace)
        XCTAssertFalse(look(html: false, font: .mono).readingFace)
        XCTAssertFalse(look(html: false, font: .mono).dress(document).contains("@font-face"))
        let face = FrameFont.face
        XCTAssertFalse(face.isEmpty, "the app carries Nunito Sans")
        XCTAssertTrue(look(html: false).dress(document).contains("<style>" + face))
    }

    func testAFrameThatCantBeClearPaintsThePanesPaperItself() {
        let document = "<html><head></head><body><pre>Hi</pre></body></html>"
        let dusk = MailLook.Palette(ink: "#eee", background: "#223", link: "#9cf", quoteLine: "#555", quoteInk: "#aaa")
        let plain = MailLook.of(html: false, prefs: .init(), darkAppearance: true, dark: night, light: dusk)
        XCTAssertFalse(plain.sheet)
        XCTAssertEqual(plain.paper, "#223", "the light's own paper, whichever palette the mail's ink comes from")
        XCTAssertFalse(plain.dress(document).contains("html{background:#223}"), "a clear frame shows the paper")
        XCTAssertTrue(plain.dress(document, clear: false).contains("html{background:#223}</style>"),
                      "one that can't paints it, after the look's transparent so it wins")
        let darkened = MailLook.of(html: true, prefs: .init(colors: .dark), darkAppearance: true, dark: night,
                                   light: dusk)
        XCTAssertTrue(darkened.dress(document, clear: false).contains("html{background:#223}</style>"))
        XCTAssertTrue(look(html: false).dress(document, clear: false).contains("html{background:#FFFDF8}</style>"))
        let sheet = look(html: true, colors: .original, dark: true)
        XCTAssertNil(sheet.paper)
        XCTAssertEqual(sheet.dress(document, clear: false), sheet.dress(document), "a sheet paints its own")
    }

    func testTheFoldIsDrawnInEveryLook() {
        for each in [look(html: true), look(html: true, colors: .dark), look(html: false)] {
            XCTAssertTrue(each.css.contains("details.mm-quote"))
        }
    }

    func testTheLookGoesInTheDocumentsHeadAndNowhereElse() {
        let document = "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"></head><body><p>&lt;/head&gt;</p></body></html>"
        let dressed = look(html: true).dress(document)
        XCTAssertTrue(dressed.hasPrefix("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><style>"))
        XCTAssertTrue(dressed.hasSuffix("</style></head><body><p>&lt;/head&gt;</p></body></html>"))
        XCTAssertEqual(look(html: true).dress("no head"), "no head")
    }

    func testAPlainQuoteIsFound() {
        XCTAssertEqual(PlainQuote.fold("Hi\nOn Mon Bo wrote:\nold").map { [$0.head, $0.quoted] }, ["Hi", "On Mon Bo wrote:\nold"])
        XCTAssertEqual(PlainQuote.fold("Hi\n> old\n> older\n").map { [$0.head, $0.quoted] }, ["Hi", "> old\n> older\n"])
        XCTAssertNil(PlainQuote.fold("On Mon Bo wrote:\nold"), "nothing above it")
        XCTAssertNil(PlainQuote.fold("\n> old"))
        XCTAssertNil(PlainQuote.fold("just text"))
    }

    func testAPlainDocumentsQuoteFoldsIntoDetailsAndEverythingStaysEscaped() {
        let text = "Hi <Bo> & \"Cy\"\nOn Mon Bo wrote:\n> it's <b>old</b>"
        let document = "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><base target=\"_blank\"></head><body><pre>"
            + PlainQuote.escaped(text) + "</pre></body></html>"
        let folded = PlainQuote.foldDocument(document)
        XCTAssertTrue(folded.contains("<pre>Hi &lt;Bo&gt; &amp; &quot;Cy&quot;</pre>"
            + "<details class=\"mm-quote\"><summary><span class=\"mm-show\">··· Show quoted text</span>"
            + "<span class=\"mm-hide\">··· Hide quoted text</span></summary>"))
        XCTAssertTrue(folded.hasSuffix("<pre>On Mon Bo wrote:\n&gt; it&#x27;s &lt;b&gt;old&lt;/b&gt;</pre></body></html>"))
        XCTAssertFalse(folded.contains("<b>"), "the mail's text never becomes markup")
        XCTAssertEqual(PlainQuote.unescaped(PlainQuote.escaped("a &amp; <b> \"q\" 'x'")), "a &amp; <b> \"q\" 'x'")
        let unquoted = document.replacingOccurrences(of: "On Mon Bo wrote:\n&gt;", with: "plain")
        XCTAssertEqual(PlainQuote.foldDocument(unquoted), unquoted, "no quote, no change")
        let rich = "<html><head></head><body><p>On Mon Bo wrote:</p></body></html>"
        XCTAssertEqual(PlainQuote.foldDocument(rich), rich, "only the core's plain document is folded")
    }

    func testTheReadingMeasureAndAFilesSize() {
        XCTAssertEqual([API.ReadWidth.narrow, .medium, .wide].map { MailLook.measure($0, size: .m) }, [561, 680, 850])
        XCTAssertEqual([0, 512, 2048, 3_500_000].map(FileSize.words), ["", "512 B", "2 KB", "3.3 MB"])
    }
}
