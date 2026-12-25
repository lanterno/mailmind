//! The contract's commands carried out (`mm_app::Command`, #90), whichever shell asks: rows filed, moved or marked, a
//! snooze set or lifted, a conversation muted, unmuted, put aside to reply to later or waited on no more, what was done
//! last taken back, a change given up on asked again, and one its server hasn't taken dropped.
//!
//! Each goes through its context's use case: filing, marks and the tray's changes through the Mailbox's filing, and so
//! its one path for a change to mail on a server (`MailCommands`), an Undo through its undo stack, and a snooze or what
//! a conversation is to a person through Attention's. Filing, moves and marks are answered once they are accepted:
//! their tries run after the answer (`tried_later`), and what becomes of them on the server reaches the shells as
//! events. An Undo is answered once it was carried out, and a discard once the change is withdrawn, on its account's
//! gate.

use mm_app::{Command, CommandDone, FilingVerb, SnoozeUntil, SnoozeWhen};
use mm_attention::snoozing::Wakes;
use mm_attention::threads::Taken;
use mm_kernel::errors::{Failure, Kind, Problem, READ_ONLY};
use mm_kernel::log::{self, Field};
use mm_mailbox::filing::{Accepting, Filed};
use mm_mailbox::undo::Undone;

use crate::app::App;

/// Carry `command` out: what it came to, or why it won't. One `undo` takes back all of what it did, by the name given
/// it here, which no other command has.
pub fn run(app: &App, command: Command) -> Result<CommandDone, Failure> {
    let word = command.word();
    let done = carried_out(app, command, &format!("command:{}", app.names.hex(8)));
    if let Err(Failure::Fault(fault)) = &done
        && *fault != READ_ONLY
    {
        log::error("commands", "%(what)s failed", &[(Field::What, word)], Some(fault.class));
    }
    done
}

/// `command` carried out, with what it did gathered on the undo stack under `group`.
fn carried_out(app: &App, command: Command, group: &str) -> Result<CommandDone, Failure> {
    if command.rows().is_some_and(<[_]>::is_empty) {
        return Err(Problem::bad_request().into());
    }
    let (filing, attention) = (&app.filing, &app.attention);
    Ok(match command {
        Command::File { verb, mut rows } => {
            // Junk is said of one sender's message, never a conversation.
            if verb == FilingVerb::Junk {
                rows.iter_mut().for_each(|row| row.conversation = None);
            }
            filed(app, filing.file_rows(verb.word(), &rows, group)?, group)
        }
        Command::Move { to, rows } => filed(app, filing.move_rows(&to, &rows, group)?, group),
        Command::Flag { flag, on, rows } => marked(filed(app, filing.flag_rows(flag.word(), on, &rows)?, group)),
        Command::Opened { rows } => marked(filed(app, filing.opened_rows(&rows)?, group)),
        Command::Snooze { rows, when } => {
            let asked = match &when {
                SnoozeWhen::Preset(preset) => Wakes::Preset(preset.word()),
                SnoozeWhen::Until(SnoozeUntil::Seconds(at)) => Wakes::At(*at),
                SnoozeWhen::Until(SnoozeUntil::Text(text)) => Wakes::Written(text),
            };
            let (hidden, until) = attention.snoozing.snooze(&rows, asked, group)?;
            CommandDone { until: Some(until), ..taken(hidden, group) }
        }
        Command::Unsnooze { rows } => taken(attention.snoozing.unsnooze(&rows)?, group),
        Command::Mute { rows } => taken(attention.muting.mute(&rows, group)?, group),
        Command::Unmute { rows } => taken(attention.muting.unmute(&rows)?, group),
        Command::ReplyLater { on, rows } => taken(attention.follow_ups.reply_later(&rows, on)?, group),
        Command::DismissFollowUp { rows } => taken(attention.follow_ups.dismiss(&rows)?, group),
        Command::Undo { group } => undone(app, group.as_deref())?,
        Command::RetryChange { id } => {
            filing.pending_retry(id)?;
            CommandDone { count: 1, ..CommandDone::default() }
        }
        Command::DiscardChange { id } => {
            filing.pending_discard(id)?;
            CommandDone { count: 1, ..CommandDone::default() }
        }
    })
}

fn number(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// What Attention made of a command's rows.
fn taken(Taken { count, rows_failed, undoable }: Taken, group: &str) -> CommandDone {
    CommandDone {
        count: number(count),
        rows_failed: number(rows_failed),
        undo_group: undoable.then(|| group.to_owned()),
        ..CommandDone::default()
    }
}

/// What the Mailbox made of a command's rows, their tries to come.
fn filed(app: &App, (filed, accepting): (Filed, Accepting), group: &str) -> CommandDone {
    tried_later(app, accepting);
    CommandDone {
        count: number(filed.taken.len()),
        failed: number(filed.failed),
        rows_failed: number(filed.rows_failed),
        partial: filed.partial,
        filed: filed.taken,
        undo_group: filed.undoable.then(|| group.to_owned()),
        ..CommandDone::default()
    }
}

/// What a mark came to: its messages are where they were.
fn marked(done: CommandDone) -> CommandDone {
    CommandDone { filed: Vec::new(), ..done }
}

/// The tries at changes accepted, once their answer has gone, as work the request set going: the clients hear what
/// became of them as events (`Filing::try_accepted`).
fn tried_later(app: &App, accepting: Accepting) {
    if !accepting.is_empty() {
        let filing = app.filing.clone();
        app.work.spawn(move || filing.try_accepted(accepting));
    }
}

/// `group`'s things taken back, or with none the last thing done. One a server couldn't be asked about is on the stack
/// again for another try, and `Undo` has logged why, and says it where nothing went back. A read-only process asks no
/// server: what it would have reversed stays on the stack for a full run.
fn undone(app: &App, group: Option<&str>) -> Result<CommandDone, Failure> {
    let done = match group {
        Some(group) => app.undo.undo_group(group),
        None => app.undo.undo_last(),
    };
    let Undone { label, reversed, failed, waiting_for_full_run } = done.map_err(|failure| match failure {
        Failure::Fault(fault) if fault != READ_ONLY => Problem::new(Kind::Unreachable, "Couldn\u{2019}t undo").into(),
        failure => failure,
    })?;
    Ok(CommandDone {
        count: number(reversed),
        failed: number(failed),
        undone: label,
        waiting_for_full_run: number(waiting_for_full_run),
        ..CommandDone::default()
    })
}
