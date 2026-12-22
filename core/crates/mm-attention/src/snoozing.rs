//! A snooze: a message hidden until it wakes, and the use cases that set one, lift one, wake what is due and undo
//! one. A preset reads in the person's own zone: the server is their machine.

use std::sync::Arc;

use mm_kernel::RowName;
use mm_kernel::errors::{Failure, Problem, READ_ONLY};
use mm_kernel::isoformat::{self, Wall};
use mm_kernel::seams::{Clock, Moment};
use mm_kernel::when::days_from_civil;
use mm_kernel::zone::{self, Zone};
use serde_json::{Value, json};

use crate::events::AttentionEvent;
use crate::ports::{AttentionBook, Copy, Events, Flags, Message, Named, SnoozeUndo};
use crate::threads::{GONE, Taken};

/// How far ahead a time someone picks may lie.
pub const MAX_AHEAD_DAYS: i64 = 366;
/// The presets the page offers.
pub const PRESETS: [&str; 4] = ["later_today", "tomorrow", "weekend", "next_week"];

const DAY: i64 = 86_400;

/// When a snooze is asked to wake.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wakes<'a> {
    /// At one of `PRESETS`, by its name.
    Preset(&'a str),
    /// At a time picked, in seconds since the epoch.
    At(i64),
    /// At a time written: a number of those seconds, or an ISO time.
    Written(&'a str),
}

/// A time someone picked has to lie ahead, and within a year: (now, now + 366 days].
pub fn in_window(until: i64, now: f64) -> bool {
    let until = until as f64;
    now < until && until <= now + (MAX_AHEAD_DAYS * DAY) as f64
}

/// The wall-clock time `local` (seconds, counted as though it were UTC) as the moment it names in `zone`.
fn placed(zone: &dyn Zone, local: i64) -> i64 {
    zone::place(zone, local)
}

fn wall_seconds(wall: Wall) -> i64 {
    let days = days_from_civil(i64::from(wall.year), wall.month, wall.day);
    days * DAY + i64::from(wall.hour * 3600 + wall.minute * 60 + wall.second)
}

/// The whole number a text writes: blanks around it, a sign, and digits with single underscores between. None where
/// it doesn't read as one, and an error where it is past what a moment holds (which no window takes).
fn whole_number(text: &str) -> Option<Result<i64, ()>> {
    let s = mm_kernel::text::strip(text);
    let digits = s.strip_prefix(['+', '-']).unwrap_or(s);
    if digits.is_empty()
        || digits.starts_with('_')
        || digits.ends_with('_')
        || digits.contains("__")
        || !digits.chars().all(|c| c.is_ascii_digit() || c == '_')
    {
        return None;
    }
    let n: String = s.chars().filter(|c| *c != '_').collect();
    Some(n.parse::<i64>().map_err(|_| ()))
}

/// The time a snooze asked for wakes at, in seconds since the epoch, or None where what was asked gives none that will
/// do.
pub fn wake_time(asked: Wakes<'_>, now: Moment, zone: &dyn Zone) -> Option<i64> {
    let picked = match asked {
        Wakes::Preset(preset) => return preset_wake(preset, now, zone),
        Wakes::At(picked) => picked,
        Wakes::Written(text) => match whole_number(text) {
            Some(Ok(picked)) => picked,
            Some(Err(())) => return None,
            None => isoformat::seconds(text, |wall| Some(placed(zone, wall_seconds(wall))))?,
        },
    };
    in_window(picked, now.seconds()).then_some(picked)
}

/// When `preset` wakes. Its day and hour are the person's wall clock: tomorrow at eight is eight o'clock tomorrow
/// whatever the clocks did overnight.
fn preset_wake(preset: &str, now: Moment, zone: &dyn Zone) -> Option<i64> {
    let now = now.whole_seconds();
    let today = zone::local(zone, now).div_euclid(DAY);
    // 1970-01-01 was a Thursday; Monday is 0.
    let weekday = (today + 3).rem_euclid(7);
    let at_eight = |days_on: i64| placed(zone, (today + days_on) * DAY + 8 * 3600);
    // The next such day after today, a week on where today is one.
    let next = |day: i64| at_eight(7 - (weekday - day).rem_euclid(7));
    match preset {
        "later_today" => {
            let later = zone::local(zone, now + 3 * 3600);
            // Where three hours on runs past midnight, the next morning: later today shouldn't wake you at two.
            Some(if later.div_euclid(DAY) > today { at_eight(1) } else { placed(zone, later - later.rem_euclid(3600)) })
        }
        "tomorrow" => Some(at_eight(1)),
        "weekend" => Some(next(5)),
        "next_week" => Some(next(0)),
        _ => None,
    }
}

/// Each preset and when it would wake at `now`, in `PRESETS`' order, as the snooze menu says beneath each, which is
/// when a snooze wakes.
pub fn preset_wakes(now: Moment, zone: &dyn Zone) -> Vec<(&'static str, i64)> {
    PRESETS.into_iter().filter_map(|preset| Some((preset, preset_wake(preset, now, zone)?))).collect()
}

/// What undoing a snooze needs of each message, as its row had it before: when it was to wake, and where it is,
/// since a pk isn't stable and the undo stack outlives it.
pub fn undo_entry(snoozed: &[Message]) -> Value {
    json!({
        "kind": "snooze",
        "pks": snoozed.iter().map(|m| m.pk).collect::<Vec<_>>(),
        "where": snoozed.iter().map(|m| json!([m.key, m.folder])).collect::<Vec<_>>(),
        "prev_until": snoozed.iter().map(|m| m.snooze_until).collect::<Vec<_>>(),
        "label": "Snoozed",
    })
}

/// One message an Undo gives back: found by `place`, its key and folder, or by `pk` in an entry from before those
/// were kept. It goes back to waking at `until`, or to not being snoozed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Restoration {
    pub pk: i64,
    pub place: Option<Copy>,
    pub until: Option<i64>,
}

/// A copy as an undo entry names it: `[key, folder]`.
pub fn copy_named(value: &Value) -> Option<Copy> {
    let named = value.as_array()?;
    let folder = named.get(1)?.as_str()?;
    Some(Copy { key: named.first().and_then(Value::as_i64), folder: folder.to_owned() })
}

/// What an undo entry gives back. A message that had no row when it was snoozed has nothing to go back to.
pub fn restorations(entry: &Value) -> Vec<Restoration> {
    let listed = |name: &str| entry.get(name).and_then(Value::as_array).cloned().unwrap_or_default();
    let (places, previous) = (listed("where"), listed("prev_until"));
    let mut out = Vec::new();
    for (i, pk) in listed("pks").iter().enumerate() {
        let Some(pk) = pk.as_i64() else { continue };
        let place = match places.get(i) {
            // It had no row.
            Some(named) if named.is_null() || named.as_array().is_some_and(Vec::is_empty) => continue,
            Some(named) => copy_named(named),
            None => None,
        };
        let until = previous.get(i).and_then(Value::as_i64).filter(|u| *u != 0);
        out.push(Restoration { pk, place, until });
    }
    out
}

/// What wires Snoozing.
#[derive(Debug)]
pub struct SnoozingParts {
    pub book: Arc<dyn AttentionBook>,
    pub flags: Arc<dyn Flags>,
    pub events: Arc<dyn Events>,
    pub clock: Arc<dyn Clock>,
    pub zone: Arc<dyn Zone>,
    /// This process only reads: a snooze, whose waking marks its mail unread on the server, is refused before
    /// anything is hidden.
    pub read_only: bool,
}

#[derive(Debug)]
pub struct Snoozing {
    book: Arc<dyn AttentionBook>,
    flags: Arc<dyn Flags>,
    events: Arc<dyn Events>,
    clock: Arc<dyn Clock>,
    zone: Arc<dyn Zone>,
    read_only: bool,
}

impl Snoozing {
    pub fn new(parts: SnoozingParts) -> Snoozing {
        let SnoozingParts { book, flags, events, clock, zone, read_only } = parts;
        Snoozing { book, flags, events, clock, zone, read_only }
    }

    /// Hide the rows until the time asked, and when that is. A read-only process refuses it (`READ_ONLY`): nothing is
    /// hidden. The mail hidden and the undo entry that brings it back are one block of the database
    /// (`AttentionBook::snooze`): both land, or neither.
    pub fn snooze(&self, rows: &[RowName], asked: Wakes<'_>, undo_group: &str) -> Result<(Taken, i64), Failure> {
        let now = self.clock.now();
        let Some(until) = wake_time(asked, now, &*self.zone) else {
            return Err(Problem::refused("bad snooze time").into());
        };
        if self.read_only {
            return Err(READ_ONLY.into());
        }
        let undo = SnoozeUndo { entry: &undo_entry, group: undo_group, now };
        let taken = self.taken(self.book.snooze(rows, until, &undo)?)?;
        Ok((Taken { undoable: true, ..taken }, until))
    }

    /// Bring the rows back now, whenever they were to wake.
    pub fn unsnooze(&self, rows: &[RowName]) -> Result<Taken, Failure> {
        self.taken(self.book.unsnooze(rows)?)
    }

    /// What the rows came to, told to who listens. Not found where none of them names anything that is there.
    fn taken(&self, Named { messages, rows_failed }: Named) -> Result<Taken, Failure> {
        if messages.is_empty() {
            return Err(Problem::not_found(GONE).into());
        }
        self.events.publish(AttentionEvent::SnoozesChanged);
        Ok(Taken { count: messages.len(), rows_failed, undoable: false })
    }

    /// `GET /api/snooze/presets`: when each preset would wake now, in the person's zone.
    pub fn presets(&self) -> Result<Value, Failure> {
        let wakes = preset_wakes(self.clock.now(), &*self.zone);
        let presets: Vec<Value> =
            wakes.into_iter().map(|(preset, until)| json!({"preset": preset, "until": until})).collect();
        Ok(json!({"presets": presets}))
    }

    /// Bring back what is due: the snooze ends, and what was read comes back unread, on its server too, or the next
    /// sync that read its flags would take that back. The database alone: the server hears through the queue. How
    /// many woke.
    pub fn wake_due(&self) -> Result<usize, Failure> {
        let now = self.clock.now();
        // A read-only process brings it back unread here alone: nothing waits for a full run to send.
        let (due, marked) = self.book.wake_due(now.whole_seconds(), &mm_kernel::when::iso(now), !self.read_only)?;
        if marked {
            self.flags.flags_queued();
        }
        if !due.is_empty() {
            let accounts: std::collections::BTreeSet<&str> = due.iter().map(|r| r.account.as_str()).collect();
            let accounts = accounts.into_iter().map(str::to_owned).collect();
            self.events.publish(AttentionEvent::SnoozeWoke { count: due.len(), accounts });
            mm_kernel::log::info(
                "snooze",
                "woke %(count)s message(s)",
                &[(mm_kernel::log::Field::Count, &due.len().to_string())],
            );
        }
        Ok(due.len())
    }

    /// Undo of a snooze: each message as it was.
    pub fn reverse(&self, entry: &Value) -> Result<(), Failure> {
        Ok(self.book.restore_snoozes(&restorations(entry))?)
    }
}
