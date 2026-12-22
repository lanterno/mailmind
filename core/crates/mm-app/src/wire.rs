//! The contract as JSON lines, for a `Session` a shell reaches across a process or a thread: the browser's worker, the
//! desktop shell's window and the daemon's socket. Each line a shell sends is a request, and the line that answers it
//! names its id back.
//!
//! What it carries is a store alone, so a list is all it answers: no command, and no change to a list to hear.

use mm_kernel::Refusal;
use serde::{Deserialize, Serialize};

use crate::list::{CloseView, OpenList, OpenedList, ShowRows, ViewAnswer};
use crate::session::Session;

/// One request from a shell.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct Request {
    pub id: u32,
    #[serde(flatten)]
    pub call: Call,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum Call {
    OpenList(OpenList),
    ShowRows(ShowRows),
    CloseView(CloseView),
}

/// The answer to the request of the same id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct Reply {
    pub id: u32,
    #[serde(flatten)]
    pub outcome: Outcome,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum Outcome {
    Opened(OpenedList),
    Served(ViewAnswer),
    Closed,
    Refused { refusal: Refusal },
}

/// The line that answers `line`. One that is not a request is refused under its id, or 0 if it has none.
pub fn answer_line(session: &Session, line: &str) -> String {
    let reply = match serde_json::from_str::<Request>(line) {
        Ok(request) => answer(session, request),
        Err(e) => {
            let id = serde_json::from_str::<serde_json::Value>(line)
                .ok()
                .and_then(|v| v.get("id")?.as_u64())
                .and_then(|id| u32::try_from(id).ok())
                .unwrap_or(0);
            // The input is not echoed: it may hold what a person typed.
            let detail = format!("not a request this core knows (line {}, column {})", e.line(), e.column());
            Reply { id, outcome: Outcome::Refused { refusal: Refusal::invalid(detail) } }
        }
    };
    // A reply is numbers, text and lists of them, which JSON always holds.
    serde_json::to_string(&reply).unwrap_or_default()
}

fn answer(session: &Session, Request { id, call }: Request) -> Reply {
    let answered = match call {
        Call::OpenList(asked) => session.open_list(asked).map(Outcome::Opened),
        Call::ShowRows(asked) => session.show_rows(asked).map(Outcome::Served),
        Call::CloseView(asked) => session.close_view(asked).map(|()| Outcome::Closed),
    };
    Reply { id, outcome: answered.unwrap_or_else(|refusal| Outcome::Refused { refusal }) }
}
