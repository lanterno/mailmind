import Foundation

/// A row's date as a mail list shows it: the time today, Yesterday, the weekday within the week, the day this year, or
/// the full date. The days are the person's calendar's, as the core counts them (`mm_kernel::relative`): the sixth day
/// back is the last a weekday says, as the seventh has today's name.
/// Where they begin is worked out once a day: asked for each row, the calendar took several times as long as the words.
@MainActor
struct RowDate {
    private static var known: RowDate?

    static func text(_ seconds: Int64, now: Date = AppSeams.clock.now) -> String {
        guard seconds != 0 else { return "" }
        return on(now).text(Date(timeIntervalSince1970: TimeInterval(seconds)))
    }

    /// The days as they stand at `now`: those known, until the day is over, or the Mac's or the phone's calendar or
    /// time zone is another.
    private static func on(_ now: Date) -> RowDate {
        let calendar = Calendar.current
        if let known, known.today.contains(now), known.calendar == calendar { return known }
        let days = RowDate(now, calendar)
        known = days
        return days
    }

    private let calendar: Calendar
    private let today: Range<Date>
    private let yesterday: Date
    private let week: Date
    private let year: Range<Date>

    private init(_ now: Date, _ calendar: Calendar) {
        let start = calendar.startOfDay(for: now)
        func day(_ offset: Int) -> Date { calendar.date(byAdding: .day, value: offset, to: start) ?? start }
        self.calendar = calendar
        today = start..<max(start, day(1))
        yesterday = day(-1)
        week = day(-6)
        year = calendar.dateInterval(of: .year, for: now).map { $0.start..<$0.end } ?? today
    }

    private func text(_ date: Date) -> String {
        if today.contains(date) { return date.formatted(date: .omitted, time: .shortened) }
        if (yesterday..<today.lowerBound).contains(date) { return String(localized: "Yesterday") }
        if (week..<today.lowerBound).contains(date) { return date.formatted(.dateTime.weekday(.abbreviated)) }
        if year.contains(date) { return date.formatted(.dateTime.month(.abbreviated).day()) }
        return date.formatted(date: .numeric, time: .omitted)
    }
}
