import CoreGraphics
import WebKit

/// How much smaller a mail laid out wider than its frame is drawn, to show whole: on the Mac and on iPhone and iPad.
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
    /// and what is returned is how wide it is now known to be.
    @MainActor static func fit(_ view: WKWebView, own: CGFloat?) async -> CGFloat? {
        let said = try? await view.callAsyncJavaScript(question, arguments: [:], in: nil, contentWorld: world)
        guard let content = width(said) else { return own }
        let frame = view.bounds.width
        guard frame > 0, view.pageZoom > 0 else { return own }
        // Zoomed out, the layout is as wide as the mail, so only a wider one is news.
        let own = content > frame / view.pageZoom + 1 ? content : own
        let zoom = zoom(frame: frame, laidOut: own)
        if abs(zoom - view.pageZoom) > 0.004 { view.pageZoom = zoom }
        return own
    }
}
