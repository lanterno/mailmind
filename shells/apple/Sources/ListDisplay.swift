import Foundation

/// What draws the list. It hears which positions a batch changed, so it redraws only those of them it shows.
@MainActor
protocol ListDisplay: AnyObject {
    func rowsChanged(_ positions: IndexSet, totalChanged: Bool)
}

/// The tables that draw one list, each held weakly. The window's list is the process's (`MailApp.shared`'s), and
/// every mail window open draws it in a table of its own, so each table hears every batch: one slot for the last
/// table to open left the others deaf once it closed, and their rows stood still.
@MainActor
final class ListDisplays {
    private struct Held {
        weak var display: (any ListDisplay)?
    }

    private var held: [Held] = []

    /// The tables drawing the list now.
    var all: [any ListDisplay] {
        held.compactMap(\.display)
    }

    /// A table starts drawing the list.
    func add(_ display: any ListDisplay) {
        held.removeAll { $0.display == nil || $0.display === display }
        held.append(Held(display: display))
    }

    /// A table stops, as its window closes; the others still hear.
    func remove(_ display: any ListDisplay) {
        held.removeAll { $0.display == nil || $0.display === display }
    }

    /// Tell every table which positions a batch changed.
    func rowsChanged(_ positions: IndexSet, totalChanged: Bool) {
        for display in all {
            display.rowsChanged(positions, totalChanged: totalChanged)
        }
    }
}

/// Runs its work soon after a request, and at most once a frame however often it is asked: a table asks on every
/// scroll event, and the core needs the window once a frame. Frames are counted by the clock, not by a display link,
/// which never fires while no display is drawing: a locked or sleeping screen, or a Mac without one.
@MainActor
final class OncePerFrame {
    private let work: @MainActor () -> Void
    private var queued = false
    private var ranAt: ContinuousClock.Instant?

    init(_ work: @escaping @MainActor () -> Void) {
        self.work = work
    }

    func request(framesPerSecond: Int) {
        guard !queued else { return }
        queued = true
        let frame = Duration.nanoseconds(1_000_000_000 / max(framesPerSecond, 1))
        let wait = ranAt.map { max(.zero, $0 + frame - AppSeams.clock.instant) } ?? .zero
        AppSeams.clock.after(wait) { [weak self] in self?.run() }
    }

    private func run() {
        queued = false
        ranAt = AppSeams.clock.instant
        work()
    }
}
