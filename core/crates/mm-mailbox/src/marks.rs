//! A mark: a flag set on a message or taken off, shown on its row at once and queued for its server.
//!
//! A message has one mark of each flag on its way at most, the last asked: a newer one takes the place of an older,
//! whose own try then finds it gone. So no older mark lands over a newer, whichever has the gate first, and what a
//! refusal puts back is what stood before either.

use mm_kernel::errors::Fault;
use serde_json::{Value, json};

use crate::command::{self, Command, Message};
use crate::command_ports::{NewCommand, Tx};

/// Who a mark is by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    /// Someone asked for it, a person or a program: they hear where its server won't have it.
    Request,
    /// MailMind set it by itself: a message opened is read, and so is what comes to a muted conversation, one woken is
    /// unread, and a filter marks what it was made for. No one waits to hear of it, so where its server won't have it,
    /// it is given back with nothing said and nothing left in the tray (`Command::is_by_itself`).
    Itself,
}

/// Queue `flags` for the server of the message `row` shows, and show them on it at once, in the caller's block: the
/// command's number, or None for a request seen before. The command keeps the flags it replaces.
pub fn queue(
    tx: &dyn Tx,
    row: &Message,
    flags: &[(&str, bool)],
    by: By,
    request: &str,
    at: &str,
) -> Result<Option<i64>, Fault> {
    let (mid, uid) = (row.mid(), u32::try_from(row.uid).ok());
    let names = |name: &str| flags.iter().any(|(flag, _)| *flag == name);
    let mut older = tx.open_changes_of(&row.account, &mid)?;
    older.retain(|mark| {
        mark.is_mark() && mark.is_of(&row.folder, uid) && mark.flags().iter().any(|(name, _)| names(name))
    });
    let mut params = command::flag_params(row, tx.uidvalidity(&row.account, &row.folder)?, flags);
    if by == By::Itself {
        params[command::BY_ITSELF] = json!(true);
    }
    // The oldest still on its way replaced what the server had. One given up on had it put back.
    let waiting = |mark: &&Command| mark.state != "error";
    for (name, stood) in older.iter().filter(waiting).rev().flat_map(Command::was) {
        if names(&name) {
            params["was"][&name] = json!(stood);
        }
    }
    let inserted = tx.insert_command(&NewCommand {
        account: &row.account,
        idempotency_key: &command::idempotency_key("flag", &row.account, &mid, row.pk, request),
        kind: "flag",
        message_id: &mid,
        src_folder: &row.folder,
        dest: None,
        params: &params,
        created_at: at,
    })?;
    let Some(id) = inserted else { return Ok(None) };
    for mark in older.iter().filter(waiting) {
        // Its server may hold it already, or be at it still.
        if mark.begun {
            tx.set_begun(id)?;
            tx.set_silent(id, mark.silent_until)?;
        }
    }
    for mark in &older {
        give_place(tx, mark, &names)?;
    }
    let shown: Vec<(String, bool)> = flags.iter().map(|(name, on)| ((*name).to_owned(), *on)).collect();
    tx.set_local_flags(row.pk, &shown)?;
    Ok(Some(id))
}

/// The flags `taken` are a newer mark's from now on: the older one keeps the rest, and goes when none is left.
fn give_place(tx: &dyn Tx, older: &Command, taken: &impl Fn(&str) -> bool) -> Result<(), Fault> {
    let mut params = older.params.clone();
    for held in ["flags", "was"] {
        if let Some(Value::Object(flags)) = params.get_mut(held) {
            flags.retain(|name, _| !taken(name));
        }
    }
    if command::flags_of(params.get("flags")).is_empty() {
        return tx.cancel_unapplied(older.id).map(drop);
    }
    tx.set_params(older.id, &params)
}
