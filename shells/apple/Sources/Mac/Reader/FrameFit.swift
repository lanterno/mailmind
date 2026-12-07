import CoreGraphics
import WebKit

/// How much smaller a mail laid out wider than its frame is drawn, to show whole, through the page's zoom: on the Mac.
/// The iPhone and iPad reader asks the same question of the same world and lays such a mail out at its own width
/// instead (`MailSheet.viewport` says why).
enum FrameFit {
    /// The content world the app asks a frame's document its questions in, which the mail's page can't see or reach.
    @MainActor static let world = WKContentWorld.world(name: "mailmind-frame")

    /// The smallest a mail is drawn: past it the words can't be read, and the frame's edge cuts the rest.
    static let least: CGFloat = 0.5

    /// The page's zoom for a frame `frame` points wide over a mail laid out `laidOut` pixels wide, or never wider
    /// than its frame (nil).
    static func zoom(frame: CGFloat, laidOut: CGFloat?) -> CGFloat {
        guard let laidOut, laidOut > 0, frame > 0 else { return 1 }
        return min(1, max(least, frame / laidOut))
    }

    /// How wide the mail's layout is: its frame's width, or more where the mail was laid out wider than its frame.
    static let question = """
        if (location.protocol !== "\(FrameScheme.scheme):" || document.readyState === "loading") return null;
        return { kind: "width", value: document.documentElement.scrollWidth };
        """

    /// A layout's width, as `question` returns it: one finite number, and nothing beside it.
    static func width(_ body: Any?) -> CGFloat? {
        guard let fields = body as? [String: Any], Set(fields.keys) == ["kind", "value"],
              fields["kind"] as? String == "width", let value = (fields["value"] as? NSNumber)?.doubleValue,
              value.isFinite, value > 0 else { return nil }
        return CGFloat(min(value, 100_000))
    }

    /// A mail laid out wider than its frame (a card 600 wide in a narrow pane) is drawn smaller, whole, as a mail
    /// app shows one: never cut off at the frame's edge. The page's zoom makes the layout's width the mail's own;
    /// a frame grown wide enough again shows it at its size. `own` is how wide the mail was found laid out before,
    /// and what is returned is how wide it is now known to be (`measured`).
    @MainActor static func fit(_ view: WKWebView, own: CGFloat?) async -> CGFloat? {
        let frame = view.bounds.width
        guard frame > 0, view.pageZoom > 0 else { return own }
        let own = await measured(frame: frame, zoom: view.pageZoom, own: own) { zoom in
            if let zoom { view.pageZoom = zoom }
            let said = try? await view.callAsyncJavaScript(question, arguments: [:], in: nil, contentWorld: world)
            return width(said)
        }
        let zoom = zoom(frame: frame, laidOut: own)
        if abs(zoom - view.pageZoom) > 0.004 { view.pageZoom = zoom }
        return own
    }

    /// How wide a mail is laid out, for a frame `frame` points wide at the page's zoom `zoom`: `laidOut` reads the
    /// layout's width at the zoom it is given, or at the one the page has (nil). Zoomed out, the layout is as wide as
    /// the mail, so only a wider one is news. But a mail that follows its frame's width and sticks out past it by as
    /// much at any width (width:100% and a padding) is wider at every zoom, and would be drawn smaller at every fit
    /// down to the least: so a layout wider than the zoomed-out frame is read again at the frame's own width.
    @MainActor static func measured(
        frame: CGFloat, zoom: CGFloat, own: CGFloat?, laidOut: (CGFloat?) async -> CGFloat?
    ) async -> CGFloat? {
        guard let content = await laidOut(nil) else { return own }
        guard content > frame / zoom + 1 else { return own }
        guard zoom < 1 else { return content }
        guard let atFrame = await laidOut(1) else { return own }
        return atFrame > frame + 1 ? atFrame : nil
    }
}
