//! How long ago something was, as a list says it: `12m ago`, `5h ago`, `yesterday`, `Oct 05`, and a card's shorter
//! `3d`; and how soon something comes: `tomorrow 9:00 AM`. Each takes the moment it is now, and the person's
//! zone where the day matters, so nothing here reads a clock.

use crate::isoformat;
use crate::seams::Moment;
use crate::when::civil;
use crate::zone::{self, Zone};

const DAY: i64 = 86_400;
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// `rel_time`: how long before `now` the time `iso` names, as a list row says it (`since`). A time with no zone is
/// UTC's. One a month or more back, or on a day still to come, is its date, as it was written; text that is no time
/// is its first ten characters.
pub fn rel_time(iso: Option<&str>, now: Moment, zone: &dyn Zone) -> String {
    let Some(iso) = iso.filter(|i| !i.is_empty()) else {
        return String::new();
    };
    let Some(time) = isoformat::read(iso) else {
        return iso.chars().take(10).collect();
    };
    let at = Moment::from_micros(time.micros_since_epoch() - time.offset.unwrap_or(0));
    since(at, now, zone, || format!("{} {:02}", MONTHS[(time.wall.month - 1) as usize], time.wall.day))
}

/// How long before `now` the moment `at` was, in words that agree with the day heads a list puts over its rows
/// (Today, Yesterday, Past week, Earlier): counted in the person's calendar days in `zone`, not in spans of 24 hours.
/// The same day is `just now` within a minute and a half, as the page says it, then minutes or hours; the day before
/// is `yesterday`, then `4d ago` within the week and `2w ago` within a month. Further back, or on a later day than
/// today, it is `date`.
pub fn since(at: Moment, now: Moment, zone: &dyn Zone, date: impl FnOnce() -> String) -> String {
    let day = |m: Moment| zone::day_and_second(zone, m.micros().div_euclid(1_000_000)).0;
    let days = day(now) - day(at);
    let seconds = (now.micros() - at.micros()).div_euclid(1_000_000);
    match days {
        0 if seconds < 90 => "just now".to_owned(),
        0 if seconds < 3600 => format!("{}m ago", seconds / 60),
        0 => format!("{}h ago", seconds / 3600),
        1 => "yesterday".to_owned(),
        2..=6 => format!("{days}d ago"),
        7..=29 => format!("{}w ago", days / 7),
        _ => date(),
    }
}

/// `ago`: how long before `now` a moment in seconds since the epoch was, shortest: `12m`, `5h`, `3d`. With no moment,
/// or 0, it is `a while`; one in the future is `0m`.
pub fn ago(ts: Option<i64>, now: Moment) -> String {
    let Some(ts) = ts.filter(|t| *t != 0) else {
        return "a while".to_owned();
    };
    let s = (now.whole_seconds() - ts).max(0);
    if s < 3600 {
        format!("{}m", s / 60)
    } else if s < DAY {
        format!("{}h", s / 3600)
    } else {
        format!("{}d", s / DAY)
    }
}

/// `rel_time_future`: when the Unix time `ts` comes, after `now`: `soon` once it is past, then `in 12m`,
/// `today 3:05 PM`, `tomorrow 9:00 AM`, `Fri 9:00 AM` within the week and `Nov 3` after, each day and clock time in the
/// person's `zone`, where a snooze to tomorrow morning was set.
pub fn rel_time_future(ts: i64, now: Moment, zone: &dyn Zone) -> String {
    let secs = (ts * 1_000_000 - now.micros()) as f64 / 1_000_000.0;
    if secs < 0.0 {
        return "soon".to_owned();
    }
    if secs < 3600.0 {
        return format!("in {}m", (secs / 60.0).floor() as i64);
    }
    let (day, of_day) = zone::day_and_second(zone, ts);
    let days_on = day - zone::day_and_second(zone, now.whole_seconds()).0;
    let (hour, minute) = (of_day / 3600, of_day % 3600 / 60);
    let clock = format!("{}:{minute:02} {}", (hour + 11) % 12 + 1, if hour < 12 { "AM" } else { "PM" });
    match days_on {
        0 => format!("today {clock}"),
        1 => format!("tomorrow {clock}"),
        d if d < 7 => format!("{} {clock}", WEEKDAYS[(day + 3).rem_euclid(7) as usize]),
        _ => {
            let (_, month, date) = civil(day);
            format!("{} {date}", MONTHS[month as usize - 1])
        }
    }
}
