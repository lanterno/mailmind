//! The contract's commands (`mm_app::Command`) as the page sends them (#90): filing rows, moving them, a mark on a
//! copy, a snooze set or lifted, a conversation muted, unmuted, put aside to reply to later or waited on no more, the last
//! thing done that can be undone taken back, a change given up on asked again, and one its server hasn't taken dropped.
//!
//! Each is a POST to a literal path named for its command, whose body is the command's fields as the contract writes
//! them, read field by field as every route reads its body. `run` runs a command as the server binds it: filing, marks
//! and the tray's changes through the Mailbox's filing, and so its one path for a change to mail on a server
//! (`MailCommands`), an Undo through its undo stack, and a snooze or what a conversation is to a person through
//! Attention's. A command answers what its use case answers, as the route of old did: filing, moving and asking again
//! once the change is accepted, what becomes of it on the server reaching the page as events; an Undo once it was carried
//! out; and a discard once the change is withdrawn, on its account's gate.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{Request, Response};
use axum::routing::post;
use mm_app::{Command, Conversation, Copy, Filing, Flag, Marked, MessageKey, Preset, Snoozed, Until, When};
use mm_attention::snoozing::{self, BULK_CAP, PRESETS, Target};
use mm_attention::threads::Named;
use mm_kernel::errors::{Failure, Fault, Problem};
use mm_kernel::parsed::as_int;
use mm_mailbox::filing::{BULK_MAX, FILING_VERBS, FLAG_NAMES, NamedCopy};
use serde_json::Value;

use super::filing::{answered, posted, undo_of, undone, with_copy};
use crate::app::App;
use crate::body::Fields;

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/command/file", post(file))
        .route("/api/command/move", post(move_rows))
        .route("/api/command/flag", post(flag))
        .route("/api/command/snooze", post(snooze))
        .route("/api/command/unsnooze", post(unsnooze))
        .route("/api/command/mute", post(mute))
        .route("/api/command/unmute", post(unmute))
        .route("/api/command/reply_later", post(reply_later))
        .route("/api/command/dismiss_follow_up", post(dismiss_follow_up))
        .route("/api/command/undo", post(undo))
        .route("/api/command/retry_change", post(retry_change))
        .route("/api/command/discard_change", post(discard_change))
}

/// Run a command a shell sent: what its use case answers, or why it won't.
pub(crate) fn run(app: &App, command: Command) -> Result<Value, Failure> {
    match command {
        Command::File { verb, rows, undo_group } => {
            // Junk is said of one sender's message, never a conversation.
            let rows = named_rows(rows, verb != Filing::Junk)?;
            answered(app, app.filing.file_many(verb.word(), &rows, undo_group.as_deref(), None))
        }
        Command::Move { to, rows, undo_group } => {
            let rows = named_rows(rows, true)?;
            answered(app, app.filing.move_many(&to, &rows, undo_group.as_deref(), None))
        }
        Command::Flag { copy, flag, on } => {
            let pk = with_copy(app, &named(copy))?;
            app.filing.set_flags(pk, &[(flag.word(), on)], None)
        }
        Command::Snooze { about, when, undo_group } => {
            let (preset, until) = match when {
                When::Preset(preset) => (Some(preset.word()), None),
                When::Until(Until::Seconds(s)) => (None, Some(snoozing::Until::Seconds(s))),
                When::Until(Until::Text(text)) => (None, Some(snoozing::Until::Text(text))),
            };
            let target = target(app, about)?;
            app.attention.snoozing.snooze(&target, preset, until.as_ref(), undo_group.as_deref())
        }
        Command::Unsnooze { about } => app.attention.snoozing.unsnooze(&target(app, about)?),
        Command::Mute { about, undo_group } => {
            app.attention.muting.mute(&conversation(app, about)?, undo_group.as_deref())
        }
        Command::Unmute { about } => app.attention.muting.unmute(&conversation(app, about)?),
        Command::ReplyLater { about, on } => app.attention.follow_ups.reply_later(&conversation(app, about)?, on),
        Command::DismissFollowUp { about } => app.attention.follow_ups.dismiss(&conversation(app, about)?),
        Command::Undo { group } => undo_of(app, group),
        Command::RetryChange { id } => app.filing.pending_retry(id),
        Command::DiscardChange { id } => app.filing.pending_discard(id),
    }
}

/// A command's body read as `read` reads it, then run.
async fn command(
    app: Arc<App>,
    request: Request<Body>,
    read: impl FnOnce(&Fields) -> Result<Command, Problem> + Send + 'static,
) -> Response<Body> {
    posted(app, request, move |app, fields| run(app, read(&fields)?)).await
}

/// `FileCommand`: a filing verb, and the rows it files.
async fn file(State(app): State<Arc<App>>, request: Request<Body>) -> Response<Body> {
    command(app, request, |body| {
        let verb = body.one_of("verb", &FILING_VERBS)?.and_then(Filing::from_word);
        let rows = marked(body)?;
        let undo_group = body.text("undo_group")?.map(str::to_owned);
        Ok(Command::File { verb: verb.ok_or_else(Problem::bad_request)?, rows, undo_group })
    })
    .await
}

/// `MoveCommand`: the folder a person picked, and the rows it takes.
async fn move_rows(State(app): State<Arc<App>>, request: Request<Body>) -> Response<Body> {
    command(app, request, |body| {
        let (to, rows) = (body.required_text("to"), marked(body));
        let undo_group = body.text("undo_group")?.map(str::to_owned);
        Ok(Command::Move { to: to?.to_owned(), rows: rows?, undo_group })
    })
    .await
}

/// `FlagCommand`: a copy, the mark, and whether it is on.
async fn flag(State(app): State<Arc<App>>, request: Request<Body>) -> Response<Body> {
    command(app, request, |body| {
        let copy = a_copy(body)?;
        let flag = body.one_of("flag", &FLAG_NAMES)?.and_then(Flag::from_word);
        let on = body.flag("on")?;
        match (flag, on) {
            (Some(flag), Some(on)) => Ok(Command::Flag { copy, flag, on }),
            _ => Err(Problem::bad_request()),
        }
    })
    .await
}

/// `SnoozeCommand`: what it is about, and when it wakes: a preset, else a time.
async fn snooze(State(app): State<Arc<App>>, request: Request<Body>) -> Response<Body> {
    command(app, request, |body| {
        let about = about(body)?;
        let preset = body.one_of("preset", &PRESETS)?.and_then(Preset::from_word);
        let until = until(body)?;
        let undo_group = body.text("undo_group")?.map(str::to_owned);
        let when = match (preset, until) {
            (Some(preset), _) => When::Preset(preset),
            (None, Some(until)) => When::Until(until),
            (None, None) => return Err(Problem::bad_request()),
        };
        Ok(Command::Snooze { about, when, undo_group })
    })
    .await
}

/// `UnsnoozeCommand`: what it is about.
async fn unsnooze(State(app): State<Arc<App>>, request: Request<Body>) -> Response<Body> {
    command(app, request, |body| Ok(Command::Unsnooze { about: about(body)? })).await
}

/// `MuteCommand`: the conversation, and the undo group it joins.
async fn mute(State(app): State<Arc<App>>, request: Request<Body>) -> Response<Body> {
    command(app, request, |body| {
        let undo_group = body.text("undo_group")?.map(str::to_owned);
        Ok(Command::Mute { about: a_conversation(body)?, undo_group })
    })
    .await
}

/// `ConversationCommand`: the conversation.
async fn unmute(State(app): State<Arc<App>>, request: Request<Body>) -> Response<Body> {
    command(app, request, |body| Ok(Command::Unmute { about: a_conversation(body)? })).await
}

/// `ReplyLaterCommand`: the conversation, and whether it goes in the stack or comes off it.
async fn reply_later(State(app): State<Arc<App>>, request: Request<Body>) -> Response<Body> {
    command(app, request, |body| {
        let on = body.flag("on")?;
        Ok(Command::ReplyLater { about: a_conversation(body)?, on: on.ok_or_else(Problem::bad_request)? })
    })
    .await
}

/// `ConversationCommand`: the conversation.
async fn dismiss_follow_up(State(app): State<Arc<App>>, request: Request<Body>) -> Response<Body> {
    command(app, request, |body| Ok(Command::DismissFollowUp { about: a_conversation(body)? })).await
}

/// `UndoCommand`: the undo group, or none for the last thing done.
async fn undo(State(app): State<Arc<App>>, request: Request<Body>) -> Response<Body> {
    undone(app, request, |body| Ok(Command::Undo { group: body.text("group")?.map(str::to_owned) }), run).await
}

/// `ChangeCommand`: the change, by the id the tray names it by.
async fn retry_change(State(app): State<Arc<App>>, request: Request<Body>) -> Response<Body> {
    command(app, request, |body| Ok(Command::RetryChange { id: body.required_number("id")? })).await
}

/// `ChangeCommand`: the change, by the id the tray names it by.
async fn discard_change(State(app): State<Arc<App>>, request: Request<Body>) -> Response<Body> {
    command(app, request, |body| Ok(Command::DiscardChange { id: body.required_number("id")? })).await
}

/// `account` and `thread_id`, which go first, or a copy of one of the conversation's messages.
fn a_conversation(body: &Fields) -> Result<Conversation, Problem> {
    let account = body.text("account")?.filter(|a| !a.is_empty());
    let thread_id = body.text("thread_id")?.filter(|t| !t.is_empty());
    let (key, folder, uid) = (body.number("key")?, body.text("folder")?, body.number("uid")?);
    match (account, thread_id, key, folder, uid) {
        (Some(account), Some(thread_id), ..) => {
            Ok(Conversation::Thread { account: account.to_owned(), thread_id: thread_id.to_owned() })
        }
        (_, _, Some(key), Some(folder), Some(uid)) => {
            Ok(Conversation::Of(Copy { key: MessageKey(key), folder: folder.to_owned(), uid }))
        }
        _ => Err(Problem::bad_request()),
    }
}

/// `Copy`: a message's key, the folder the copy is in and its uid there, each given.
fn a_copy(fields: &Fields) -> Result<Copy, Problem> {
    let key = MessageKey(fields.required_number("key")?);
    let folder = fields.required_text("folder")?.to_owned();
    Ok(Copy { key, folder, uid: fields.required_number("uid")? })
}

/// `rows`: each `MarkedRow`, one at least and `BULK_MAX` at most, refused whole past that, never cut short.
fn marked(body: &Fields) -> Result<Vec<Marked>, Problem> {
    let rows = body.list("rows", |row| Ok(Marked { copy: a_copy(row)?, whole: row.flag("whole")? == Some(true) }))?;
    match rows {
        Some(rows) if !rows.is_empty() && rows.len() <= BULK_MAX => Ok(rows),
        _ => Err(Problem::bad_request()),
    }
}

/// `account` and `thread_id`, a conversation, which goes before `copies`, at most `BULK_CAP` of them: one or the
/// other.
fn about(body: &Fields) -> Result<Snoozed, Problem> {
    let account = body.text("account")?.filter(|a| !a.is_empty());
    let thread_id = body.text("thread_id")?.filter(|t| !t.is_empty());
    if body.values("copies")?.is_some_and(|listed| listed.len() > BULK_CAP) {
        return Err(Problem::bad_request());
    }
    let copies = body.list("copies", a_copy)?;
    match (account, thread_id, copies) {
        (Some(account), Some(thread_id), _) => {
            Ok(Snoozed::Thread { account: account.to_owned(), thread_id: thread_id.to_owned() })
        }
        (_, _, Some(copies)) if !copies.is_empty() => Ok(Snoozed::Copies { copies }),
        _ => Err(Problem::bad_request()),
    }
}

/// `until`: seconds, or text.
fn until(body: &Fields) -> Result<Option<Until>, Problem> {
    match body.given("until") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(Until::Text(text.clone()))),
        Some(given @ (Value::Number(_) | Value::Bool(_))) => {
            as_int(given).map(|s| Some(Until::Seconds(s))).ok_or_else(Problem::bad_request)
        }
        Some(_) => Err(Problem::bad_request()),
    }
}

/// A row's copy as filing names one, and whether it stands for its conversation where the verb takes one.
fn named_rows(rows: Vec<Marked>, whole_allowed: bool) -> Result<Vec<(NamedCopy, bool)>, Problem> {
    if rows.is_empty() || rows.len() > BULK_MAX {
        return Err(Problem::bad_request());
    }
    Ok(rows.into_iter().map(|row| (named(row.copy), row.whole && whole_allowed)).collect())
}

fn named(copy: Copy) -> NamedCopy {
    (copy.key.0, copy.folder, Some(copy.uid))
}

/// The conversation a command names, as Attention names one: by a copy, that of the message it is a copy of, which may
/// have moved since.
fn conversation(app: &App, about: Conversation) -> Result<Named, Fault> {
    match about {
        Conversation::Thread { account, thread_id } => {
            Ok(Named { account: Some(account), thread_id: Some(thread_id), pk: None })
        }
        Conversation::Of(Copy { key, folder, uid }) => {
            let pk = app.attention.message_pk(key.0, Some(&folder), Some(uid))?;
            Ok(Named { account: None, thread_id: None, pk })
        }
    }
}

/// What a snooze names, by the pks its copies have now: a conversation goes first, and a copy no longer there is left
/// out.
fn target(app: &App, about: Snoozed) -> Result<Target, Fault> {
    match about {
        Snoozed::Thread { account, thread_id } => {
            Ok(Target { account: Some(account), thread_id: Some(thread_id), pks: None, pk: None })
        }
        Snoozed::Copies { copies } => {
            let mut there = Vec::new();
            for copy in copies {
                there.extend(app.attention.copy_pk(copy.key.0, &copy.folder, Some(copy.uid))?);
            }
            Ok(Target { account: None, thread_id: None, pks: Some(there), pk: None })
        }
    }
}
