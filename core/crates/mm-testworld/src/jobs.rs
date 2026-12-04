//! `work <job> <JSON>`: one pass of a background job, as a worker would run it, given the arguments in the JSON list
//! (`tests/support/served.py` says what each does). Those this server has yet: a folder's sync, waking what is snoozed, the
//! minute's round of follow-ups, a pass of the change queue, an account's reconcile, a pass of the outbox and a round
//! of the drafts' pushes; the forget round; a round of the body backfill and one of warming folders beyond the Inbox;
//! a try of the accounts whose servers didn't answer; a round of the expiry rules; and the assistant's triage, a reply
//! drafted ahead and a run of Tidy. A job the Rust server doesn't run yet says so. `work kicked` runs a pass of each job the server kicked since
//! the last, as its lane would have run it then: one that takes arguments (a folder's sync) is let go.

use mm_server::App;
use serde_json::Value;

/// The jobs whose pass the protocol names a folder or an account for, which a kick doesn't.
const TAKES_ARGUMENTS: [&str; 2] = ["sync", "reconcile"];
/// What a job the Rust server doesn't run yet says.
const NOT_YET: &str = "not on the Rust server yet";

/// The protocol's answer to `work <argument>`: `ok`, or `failed <why>`, naming only a class, never a value.
pub fn work(app: &App, argument: &str) -> String {
    let (job, given) = argument.split_once(' ').unwrap_or((argument, "[]"));
    let Ok(Value::Array(args)) = serde_json::from_str::<Value>(given) else {
        return format!("failed {job}: the arguments aren't a JSON list");
    };
    let text = |i: usize| args.get(i).and_then(Value::as_str).unwrap_or_default();
    let done = match job {
        "kicked" => {
            for name in app.jobs.kicked() {
                if TAKES_ARGUMENTS.contains(&name.as_str()) {
                    continue;
                }
                let said = work(app, &name);
                if said != "ok" && !said.ends_with(NOT_YET) {
                    return said;
                }
            }
            Ok(())
        }
        "sync" => app.ingest.sync_folder(text(0), text(1), false, None).map(|_| ()).map_err(|e| e.class().to_owned()),
        "snoozes" => app.attention.snoozing.wake_due().map(|_| ()).map_err(|failure| failure.to_string()),
        "follow-ups" => app.attention.follow_ups.tick().map(|_| ()).map_err(|failure| failure.to_string()),
        "commands" => app.commands.drain().map_err(|fault| fault.class.to_owned()),
        "reconcile" => app.reconciler.auto_reconcile_one(text(0)).map_err(|fault| fault.class.to_owned()),
        // Compose's: a pass of the outbox, and a round of the drafts' pushes.
        "outbox" => app.compose.delivery.deliver().map_err(|fault| fault.class.to_owned()),
        "drafts" => app.compose.drafting.push_round().map(drop).map_err(|fault| fault.class.to_owned()),
        // The forget round: keys with no copy left, finished changes and finished batches, a month on.
        "forget" => app
            .forgetting
            .round()
            .map_err(|fault| fault.class)
            .and_then(|_| app.background.forget_batches_round())
            .map(drop)
            .map_err(str::to_owned),
        // The assistant's triage of what it hasn't summarized, a reply drafted ahead and a run of Tidy, each for
        // someone who turned it on.
        "assess" => app.background.assess_round().map(drop).map_err(str::to_owned),
        "draft-ahead" => app.background.draft_ahead_round().map(drop).map_err(str::to_owned),
        "tidy" => app.background.tidy_round().map(drop).map_err(str::to_owned),
        // The Mailbox's: a round of the body backfill, and one of warming folders beyond the Inbox, every account's.
        "backfill" => app.backfill.round().map(drop).map_err(|fault| fault.class.to_owned()),
        "warm" => app.warming.tick(None).map_err(|fault| fault.class.to_owned()),
        // A round of the expiry rules, every account's.
        "expire" => app.cleanups.expiry.round().map_err(|fault| fault.class.to_owned()),
        // The accounts whose servers didn't answer, tried again.
        "retry" => {
            app.syncing.try_unreached();
            Ok(())
        }
        _ => return format!("failed {job}: {NOT_YET}"),
    };
    match done {
        Ok(()) => "ok".to_owned(),
        Err(why) => format!("failed {job}: {why}"),
    }
}
