//! The Mailbox's reads beside its lists, which are the contract's (`contract`): a conversation, the views that aren't
//! folders counted, and what the brief is built from.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{Method, Response, Uri};
use axum::routing::get;
use mm_kernel::errors::{Failure, Problem};
use mm_kernel::parsed::text_as_int;

use super::run;
use crate::answer;
use crate::app::App;
use crate::query::Query;

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/thread", get(thread))
        .route("/api/folders/across", get(folders_across))
        .route("/api/digest", get(digest))
}

pub(super) fn query(uri: &Uri) -> Query {
    Query::parse(uri.query().unwrap_or_default().as_bytes())
}

fn refused(problem: Problem, method: &Method, uri: &Uri) -> Response<Body> {
    answer::failure(&Failure::Problem(problem), method.as_str(), uri.path())
}

/// A conversation's messages, oldest first: with `key`, the one that message is in now where none is left under
/// `thread_id`.
async fn thread(State(app): State<Arc<App>>, method: Method, uri: Uri) -> Response<Body> {
    let given = query(&uri);
    let key = match given.text("key").map(|n| text_as_int(n).ok_or_else(Problem::bad_request)).transpose() {
        Ok(key) => key,
        Err(problem) => return refused(problem, &method, &uri),
    };
    let account = given.text("account").map(str::to_owned);
    let thread_id = given.text("thread_id").map(str::to_owned);
    run(&app, &method, &uri, move |app| app.reading.lists.thread(account.as_deref(), thread_id.as_deref(), key)).await
}

/// Snoozed, Muted, Waiting and Reply Later counted over every account, for the rail on All inboxes.
async fn folders_across(State(app): State<Arc<App>>, method: Method, uri: Uri) -> Response<Body> {
    run(&app, &method, &uri, |app| app.reading.lists.across_accounts()).await
}

/// The items the brief is built from, and what the page needs as it opens: the identities to send from, the sync's
/// state and the AI's.
async fn digest(State(app): State<Arc<App>>, method: Method, uri: Uri) -> Response<Body> {
    run(&app, &method, &uri, |app| app.reading.digest.answer()).await
}
