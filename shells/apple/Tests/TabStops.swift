import AppKit
import SwiftUI

/// What Tab stops at in a window of the app's views, and whether Meadow's focus ring is drawn there.
@MainActor
enum TabStops {
    /// `view` in a window of its own, far off the screen, once it has laid out.
    static func window(_ view: some View, size: CGSize) async throws -> (window: NSWindow, host: NSView) {
        _ = NSApplication.shared
        // Some views look at what brought them the keyboard, which is no key of an earlier test's.
        RealKeys.forgetTheLast()
        let host = NSHostingView(rootView: view.frame(width: size.width, height: size.height).meadowLight(.day)
            .environment(\.meadowOpaqueSnapshot, true))
        host.sizingOptions = []
        host.frame = CGRect(origin: .zero, size: size)
        let window = NSWindow(contentRect: host.frame, styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        RealKeys.key(window)
        try await settle(host)
        return (window, host)
    }

    static func settle(_ host: NSView) async throws {
        for _ in 0..<30 {
            host.layoutSubtreeIfNeeded()
            try await Task.sleep(for: .milliseconds(10))
        }
    }

    /// The view SwiftUI keeps for each control in `view` that the keyboard may go to. A button has one whether or not
    /// keyboard navigation is on in the Mac's settings: while it is off, the button's takes no keyboard.
    static func all(in view: NSView) -> [NSView] {
        (String(describing: type(of: view)).contains("KeyViewProxy") ? [view] : []) + view.subviews.flatMap(all(in:))
    }

    /// Press Tab in `window` until `there`, past whatever else the Mac's keyboard settings let it reach.
    static func tab(in window: NSWindow, host: NSView, until there: () -> Bool) async throws {
        for _ in 0..<30 {
            try RealKeys.press("\t", 48, in: window)
            try await settle(host)
            if there() { return }
        }
    }

    /// Where the button called `name` stands in `host`, as VoiceOver finds it (`Find.assistive`).
    static func button(_ name: String, in window: NSWindow, host: NSView) throws -> CGRect {
        let found = try Find.role(.button, name, in: window)
        let screen = (found.element as AnyObject).accessibilityFrame?() ?? .zero
        return host.convert(window.convertFromScreen(screen), from: nil)
    }

    /// Whether the whole ring is drawn round what stands at `frame` in `host`: its colour across the middle of each of
    /// the four sides, within 6 points of it.
    static func ringed(_ frame: CGRect, in host: NSView) -> Bool {
        host.displayIfNeeded()
        guard let picture = host.bitmapImageRepForCachingDisplay(in: host.bounds),
              let ring = NSColor(MeadowPalette.day.focus).usingColorSpace(.sRGB) else { return false }
        host.cacheDisplay(in: host.bounds, to: picture)
        let scale = CGFloat(picture.pixelsWide) / host.bounds.width
        func isRing(_ x: CGFloat, _ y: CGFloat) -> Bool {
            guard host.bounds.contains(CGPoint(x: x, y: y)),
                  let seen = picture.colorAt(x: Int(x * scale), y: Int(y * scale))?.usingColorSpace(.sRGB),
                  seen.alphaComponent > 0.9 else { return false }
            // The picture's own colour space shifts each part a little.
            return abs(seen.redComponent - ring.redComponent) < 0.12
                && abs(seen.greenComponent - ring.greenComponent) < 0.12
                && abs(seen.blueComponent - ring.blueComponent) < 0.12
        }
        let near = Array(stride(from: CGFloat(-6), through: 6, by: 0.5))
        return near.contains { isRing(frame.minX + $0, frame.midY) }
            && near.contains { isRing(frame.maxX + $0, frame.midY) }
            && near.contains { isRing(frame.midX, frame.minY + $0) }
            && near.contains { isRing(frame.midX, frame.maxY + $0) }
    }

    /// The box `meadowComposeField` draws round a field `width` wide, where the field's own view is only its text's.
    static func box(of field: NSView, width: CGFloat, in host: NSView) -> CGRect {
        let text = host.convert(field.bounds, from: field)
        return CGRect(x: text.midX - width / 2, y: text.midY - 16, width: width, height: 32)
    }
}
