import XCTest

@MainActor
final class OncePerFrameTests: XCTestCase {
    func testRequestsWithinAFrameRunOnce() {
        var runs = 0
        let once = OncePerFrame { runs += 1 }
        for _ in 0..<10 { once.request(framesPerSecond: 60) }
        settle(for: 0.05)
        XCTAssertEqual(runs, 1)
    }

    func testTheNextRunWaitsForTheNextFrame() {
        var ran: [UInt64] = []
        let once = OncePerFrame { ran.append(clock_gettime_nsec_np(CLOCK_UPTIME_RAW)) }
        once.request(framesPerSecond: 20)
        settle(for: 0.01)
        once.request(framesPerSecond: 20)
        settle(for: 0.15)
        XCTAssertEqual(ran.count, 2)
        XCTAssertGreaterThanOrEqual(ran[1] - ran[0], 49_000_000, "a 20 fps frame is 50 ms")
    }

    /// Let the main queue run for `seconds`.
    private func settle(for seconds: Double) {
        let passed = expectation(description: "time passed")
        DispatchQueue.main.asyncAfter(deadline: .now() + seconds) { passed.fulfill() }
        wait(for: [passed], timeout: seconds + 1)
    }
}
