import Foundation

/// What measure mode says of step 0's mailbox before its first rows: each stage once, as it is reached, with the time
/// since the process started, then the end of the run when the mailbox failed or the rows took longer than `limit`.
/// The iPhone smoke check once ended before its first rows having said nothing at all; this says where it was.
struct OpeningWatch {
    /// Inside smoke.sh's five minutes for a launch, so the run says where it waits before it is cut off.
    static let limit: TimeInterval = 240

    enum Next: Equatable {
        case wait
        case say(String)
        case end(String)
    }

    private var said: Demo.Stage?

    /// What to do on a look at the mailbox's `stage`, `elapsed` seconds after the process started.
    mutating func look(at stage: Demo.Stage, after elapsed: TimeInterval) -> Next {
        if case .failed(let why) = stage { return .end("failed: \(why)") }
        if stage != said {
            said = stage
            return .say("stage=\(Self.name(stage)) at_ms=\(String(format: "%.1f", elapsed * 1000))")
        }
        if elapsed >= Self.limit {
            return .end("stuck: no rows \(Int(Self.limit)) seconds after launch, the mailbox at stage=\(Self.name(stage))")
        }
        return .wait
    }

    private static func name(_ stage: Demo.Stage) -> String {
        switch stage {
        case .starting: "starting"
        case .makingMailbox: "making_mailbox"
        case .open: "open"
        case .failed: "failed"
        }
    }
}
