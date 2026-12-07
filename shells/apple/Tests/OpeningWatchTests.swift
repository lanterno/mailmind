import XCTest

/// Measure mode's word on step 0's mailbox before its first rows, which the smoke check prints when it fails.
final class OpeningWatchTests: XCTestCase {
    func testSaysEachStageOnceAsItIsReached() {
        var watch = OpeningWatch()
        XCTAssertEqual(watch.look(at: .starting, after: 0.25), .say("stage=starting at_ms=250.0"))
        XCTAssertEqual(watch.look(at: .starting, after: 0.3), .wait, "a stage already said is not said again")
        XCTAssertEqual(watch.look(at: .makingMailbox, after: 0.4), .say("stage=making_mailbox at_ms=400.0"))
        XCTAssertEqual(watch.look(at: .makingMailbox, after: 3), .wait)
        XCTAssertEqual(watch.look(at: .open, after: 3.5), .say("stage=open at_ms=3500.0"))
        XCTAssertEqual(watch.look(at: .open, after: 4), .wait)
    }

    func testAFailedMailboxEndsTheRunSayingWhy() {
        var watch = OpeningWatch()
        _ = watch.look(at: .starting, after: 0.2)
        XCTAssertEqual(watch.look(at: .failed("the disk is full"), after: 1), .end("failed: the disk is full"))
    }

    func testRowsThatNeverComeEndTheRunSayingWhereItWaits() {
        var watch = OpeningWatch()
        _ = watch.look(at: .open, after: 2)
        XCTAssertEqual(watch.look(at: .open, after: OpeningWatch.limit - 1), .wait)
        XCTAssertEqual(watch.look(at: .open, after: OpeningWatch.limit),
                       .end("stuck: no rows 240 seconds after launch, the mailbox at stage=open"))
    }

    func testAStageReachedLateIsSaidBeforeTheRunEnds() {
        var watch = OpeningWatch()
        XCTAssertEqual(watch.look(at: .makingMailbox, after: OpeningWatch.limit + 1),
                       .say("stage=making_mailbox at_ms=241000.0"))
        XCTAssertEqual(watch.look(at: .makingMailbox, after: OpeningWatch.limit + 1),
                       .end("stuck: no rows 240 seconds after launch, the mailbox at stage=making_mailbox"))
    }

    func testTheLimitIsInsideTheSmokeChecksFiveMinutes() {
        XCTAssertLessThan(OpeningWatch.limit, 300, "smoke.sh cuts a launch off at five minutes, saying nothing")
    }
}
