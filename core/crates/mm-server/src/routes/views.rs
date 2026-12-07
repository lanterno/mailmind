//! The page's lists held as the core's views (`views`): one opened, the rows it shows said, and let go.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, Method, Response, Uri};
use axum::routing::post;
use mm_kernel::errors::{Failure, Problem};
use mm_mailbox::lists::Held;

use crate::app::App;
use crate::body::Fields;
use crate::views::MOST_SHOWN;

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/view/open", post(open))
        .route("/api/view/visible", post(visible))
        .route("/api/view/close", post(close))
}

/// `OpenViewBody`: one account's folder (`list` "folder", with `account` and `folder`) or every account's Inbox
/// (`list` "inboxes"), as one row a conversation when `grouped`, and the rows it shows first, if it says.
async fn open(State(app): State<Arc<App>>, method: Method, uri: Uri, headers: HeaderMap, body: Body) -> Response<Body> {
    let given = match crate::body::object(uri.path(), &headers, body).await {
        Ok(body) => opening(&body),
        Err(refused) => return *refused,
    };
    let me = app.clone();
    super::run(&app, &method, &uri, move |_| {
        let (list, grouped, shown) = given?;
        me.views.open(&me, list, grouped, shown)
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

type Opening = (Held, bool, Option<(u32, u32)>);

fn opening(body: &Fields) -> Result<Opening, Failure> {
    let list = match body.one_of("list", &["folder", "inboxes"])? {
        Some("folder") => Held::Folder {
            account: body.required_text("account")?.to_owned(),
            folder: body.required_text("folder")?.to_owned(),
        },
        Some(_) => Held::Inboxes,
        None => return Err(Problem::bad_request().into()),
    };
    Ok((list, body.flag("grouped")?.unwrap_or(false), shown(body)?))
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
