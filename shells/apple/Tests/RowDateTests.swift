import XCTest

/// A row's date where the app says it itself: by the person's calendar days, not by spans of 24 hours.
@MainActor
final class RowDateTests: XCTestCase {
    /// A Wednesday, at noon.
    private let now = Date(timeIntervalSince1970: TimeInterval(Fixture.noon("2026-06-17")))

    func testARowSaysTheTimeTheDayOrTheDate() {
        let midnight = Calendar.current.startOfDay(for: now)
        XCTAssertEqual(text(midnight), midnight.formatted(date: .omitted, time: .shortened), "today's first second")
        XCTAssertEqual(text(now + 3600), (now + 3600).formatted(date: .omitted, time: .shortened), "later today")
        XCTAssertEqual(text(midnight - 1), String(localized: "Yesterday"), "yesterday's last second")
        XCTAssertEqual(text(day(-1)), String(localized: "Yesterday"))
        for back in 2...6 {
            XCTAssertEqual(text(day(-back)), day(-back).formatted(.dateTime.weekday(.abbreviated)), "\(back) days back")
        }
        XCTAssertEqual(text(day(-7) + 3600), day(-7).formatted(.dateTime.month(.abbreviated).day()),
                       "a week back less an hour is a day of today's name, so it says its date")
        XCTAssertEqual(text(day(1)), day(1).formatted(.dateTime.month(.abbreviated).day()), "a clock ahead of ours")
        XCTAssertEqual(text(day(-365)), day(-365).formatted(date: .numeric, time: .omitted), "another year")
        XCTAssertEqual(RowDate.text(0, now: now), "", "no date")
    }

    /// The days are kept from row to row, and worked out again once today is over.
    func testTheDaysMoveOnAtMidnight() {
        let at = now
        XCTAssertEqual(text(at), at.formatted(date: .omitted, time: .shortened))
        XCTAssertEqual(RowDate.text(Int64(at.timeIntervalSince1970), now: day(1)), String(localized: "Yesterday"))
        XCTAssertEqual(RowDate.text(Int64(at.timeIntervalSince1970), now: day(2)),
                       at.formatted(.dateTime.weekday(.abbreviated)))
        XCTAssertEqual(text(at), at.formatted(date: .omitted, time: .shortened), "and back, as a clock set right goes")
    }

    private func text(_ date: Date) -> String {
        RowDate.text(Int64(date.timeIntervalSince1970), now: now)
    }

    /// Noon, `offset` days from now.
    private func day(_ offset: Int) -> Date {
        Calendar.current.date(byAdding: .day, value: offset, to: now) ?? now
    }
}
