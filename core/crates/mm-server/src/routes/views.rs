//! The page's lists held as the core's views (`views`): one opened, the rows it shows said, a change heard, and let go.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, Method, Response, Uri};
use axum::routing::post;
use mm_discovery::search::Asked;
use mm_kernel::errors::{Failure, Problem};
use mm_mailbox::lists::{Held, Kept, Marked, Only};
use mm_mailbox::ports::Conversation;
use serde_json::Value;

use crate::app::App;
use crate::body::Fields;
use crate::views::{BriefList, MOST_SHOWN, Of};

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/view/open", post(open))
        .route("/api/view/visible", post(visible))
        .route("/api/view/changed", post(changed))
        .route("/api/view/close", post(close))
}

/// `OpenViewBody`: one account's folder (`list` "folder", with `account` and `folder`) or every account's Inbox
/// (`list` "inboxes"), as one row a conversation when `grouped`, held to the rows a tab shows (`only`, with the copy
/// open in the reader, `keep`) if it says; a view that isn't a folder (`list` "snoozed", "muted", "waiting" or
/// "replylater"), over `account` or every account; a search (`list` "search", with `q` and as `/api/search` reads
/// `scope`, `account`, `thread` and `lane`); or one of the brief's lists (`list` "brief", with `brief` and a topic's
/// `label`); and the rows it shows first, if it says.
async fn open(State(app): State<Arc<App>>, method: Method, uri: Uri, headers: HeaderMap, body: Body) -> Response<Body> {
    let given = match crate::body::object(uri.path(), &headers, body).await {
        Ok(body) => opening(&body),
        Err(refused) => return *refused,
    };
    let me = app.clone();
    super::run(&app, &method, &uri, move |_| {
        let (of, keep, shown) = given?;
        me.views.open(&me, of, keep, shown)
    })
    .await
}

/// `ViewShownBody`: the view, and the rows of it the page shows.
async fn visible(
    State(app): State<Arc<App>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response<Body> {
    let given = match crate::body::object(uri.path(), &headers, body).await {
        Ok(body) => view(&body).and_then(|id| Ok((id, shown(&body)?.ok_or_else(Problem::bad_request)?))),
        Err(refused) => return *refused,
    };
    super::run(&app, &method, &uri, move |app| {
        let (id, (first, count)) = given?;
        app.views.visible(id, first, count)
    })
    .await
}

/// `ViewChangedBody`: the view whose list the event stream says may have changed, and the copy open in the reader now
/// (`keep`), which a tab holds where it stands. It reads its list again and answers what moved of the rows the page
/// holds.
async fn changed(
    State(app): State<Arc<App>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response<Body> {
    let given = match crate::body::object(uri.path(), &headers, body).await {
        Ok(body) => view(&body).and_then(|id| Ok((id, kept(&body)?))),
        Err(refused) => return *refused,
    };
    let me = app.clone();
    super::run(&app, &method, &uri, move |_| {
        let (id, keep) = given?;
        me.views.changed(&me, id, keep)
    })
    .await
}

/// `ViewBody`: the view the page no longer shows.
async fn close(
    State(app): State<Arc<App>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response<Body> {
    let given = match crate::body::object(uri.path(), &headers, body).await {
        Ok(body) => view(&body),
        Err(refused) => return *refused,
    };
    super::run(&app, &method, &uri, move |app| app.views.close(given?)).await
}

type Opening = (Of, Option<Kept>, Option<(u32, u32)>);

/// The tabs a held list may be opened as, by the name `only` gives each.
const TABS: [(&str, Only); 3] =
    [("everything", Only::Everything), ("needs_you", Only::NeedsYou), ("unread", Only::Unread)];

/// The views that aren't folders, by the name `list` gives each.
const MARKED: [(&str, Marked); 4] = [
    ("snoozed", Marked::Snoozed),
    ("muted", Marked::Muted),
    ("waiting", Marked::Waiting),
    ("replylater", Marked::ReplyLater),
];

/// The lists a view may be of, by the name `list` gives each.
const LISTS: [&str; 8] = ["folder", "inboxes", "snoozed", "muted", "waiting", "replylater", "search", "brief"];

/// Every field the body may name is read, whichever list it names, so one of the wrong kind is a bad request for any.
fn opening(body: &Fields) -> Result<Opening, Failure> {
    let list = body.one_of("list", &LISTS)?.ok_or_else(Problem::bad_request)?;
    let account = body.text("account")?;
    body.text("folder")?;
    let (grouped, only) = (body.flag("grouped")?.unwrap_or(false), only(body)?);
    let (q, scope) = (body.text("q")?, body.text("scope")?);
    let (thread, lane) = (body.text("thread")?, body.text("lane")?);
    let (brief, label) = (body.one_of("brief", &["needs_you", "safe_to_file", "topic"])?, body.text("label")?);
    let (keep, shown) = (kept(body)?, shown(body)?);
    let of = match list {
        "folder" => {
            let (account, folder) = (body.required_text("account")?, body.required_text("folder")?);
            Of::Held { list: Held::Folder { account: account.to_owned(), folder: folder.to_owned() }, grouped, only }
        }
        "inboxes" => Of::Held { list: Held::Inboxes, grouped, only },
        "search" => {
            let q = mm_kernel::text::strip(q.unwrap_or_default());
            Of::Search(Asked::new(q, scope, account, 1, 0, thread, lane))
        }
        "brief" => Of::Brief(match brief {
            Some("needs_you") => BriefList::NeedsYou,
            Some("safe_to_file") => BriefList::SafeToFile,
            Some(_) => BriefList::Topic(label.ok_or_else(Problem::bad_request)?.to_owned()),
            None => return Err(Problem::bad_request().into()),
        }),
        named => {
            let list = MARKED.iter().find(|(name, _)| *name == named).map(|(_, list)| *list);
            Of::Marked {
                list: list.ok_or_else(Problem::bad_request)?,
                account: account.filter(|a| !a.is_empty()).map(str::to_owned),
            }
        }
    };
    Ok((of, keep, shown))
}

/// `only`, one of `TABS`: the Inbox's tab a held list is held to, if any. Without one every row is held, the kept copy
/// among them.
fn only(body: &Fields) -> Result<Option<Only>, Failure> {
    let names = TABS.map(|(name, _)| name);
    Ok(body
        .one_of("only", &names)?
        .and_then(|named| TABS.iter().find(|(name, _)| *name == named).map(|(_, only)| *only)))
}

/// `keep`, the copy open in the reader (`key`, `folder` and `uid`), if one is, and the conversation it is read in
/// (`account` and `thread`, both or neither) where it is open as one.
fn kept(body: &Fields) -> Result<Option<Kept>, Failure> {
    Ok(match body.given("keep") {
        None | Some(Value::Null) => None,
        Some(Value::Object(fields)) => Some(crate::asked::inside("keep", || {
            let copy = body.nested(fields);
            let (key, folder, uid) =
                (copy.required_number("key"), copy.required_text("folder"), copy.required_number("uid"));
            let thread = match (copy.text("account")?, copy.text("thread")?) {
                (Some(account), Some(thread)) => {
                    Some(Conversation { account: account.into(), thread_id: Some(thread.to_owned()) })
                }
                (None, None) => None,
                _ => return Err(Problem::bad_request()),
            };
            Ok::<_, Problem>(Kept { key: key?, folder: folder?.to_owned(), uid: uid?, thread })
        })?),
        Some(_) => return Err(Problem::bad_request().into()),
    })
}

fn view(body: &Fields) -> Result<u32, Failure> {
    whole(body.required_number("view")?)
}

/// `first` and `count` together, or neither: a count of no more than `MOST_SHOWN`.
fn shown(body: &Fields) -> Result<Option<(u32, u32)>, Failure> {
    match (body.number("first")?, body.number("count")?) {
        (None, None) => Ok(None),
        (Some(first), Some(count)) => {
            let (first, count) = (whole(first)?, whole(count)?);
            if count > MOST_SHOWN {
                return Err(Problem::refused("Show fewer rows at once.").into());
            }
            Ok(Some((first, count)))
        }
        _ => Err(Problem::bad_request().into()),
    }
}

/// A number no less than 0 that fits a row's place.
fn whole(n: i64) -> Result<u32, Failure> {
    u32::try_from(n).map_err(|_| Problem::bad_request().into())
}
