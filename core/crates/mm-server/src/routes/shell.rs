//! The shell the page runs in and what it may offer there (`GET /api/shell`): the desktop's (the served page, the Mac
//! app) or a webmail install's, who is signed in, the account types and credential styles a person meets, and what
//! each feature that only a person's own machine has is.
//!
//! Each answer is what a use case does, read from it: the Directory says which accounts and credentials it takes and
//! whether it keeps an AI key or the Bridge's password, and the exports whether they make a snapshot of the database.
//! A route never refuses a feature by its shell; the use case does, so the page and the server can't disagree.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{Method, Response, Uri};
use axum::routing::get;
use mm_kernel::errors::Failure;
use serde_json::{Value, json};

use crate::app::{App, Shell};

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new().route("/api/shell", get(shell))
}

/// The shell, who is signed in to it, and what it may offer (`Shelled`).
async fn shell(State(app): State<Arc<App>>, method: Method, uri: Uri) -> Response<Body> {
    super::run(&app, &method, &uri, shelled).await
}

fn shelled(app: &App) -> Result<Value, Failure> {
    let directory = &app.directory;
    let signed_in = app.tokens.as_ref().and_then(|tokens| tokens.email()).map(|email| json!({"email": email}));
    // A model on this machine, and a provider of one's own choosing, are the desktop's: a webmail person's AI goes only
    // where the install says, with its key (`assistant_wiring`'s `fixed_url`), and finds no model server
    // (`real::seams_for_person`).
    let desktop = app.shell == Shell::Desktop;
    Ok(json!({
        "shell": app.shell.name(),
        "signed_in": signed_in,
        "account_types": directory.account_types(),
        "credential_styles": directory.credential_styles(),
        "can": {
            "add_accounts": directory.adds_accounts(),
            "proton_bridge": directory.keeps_bridge_password(),
            "local_models": desktop,
            "own_ai_key": directory.keeps_api_keys(),
            "choose_ai_provider": desktop,
            "download_database": app.reading.exports.snapshots(),
        },
        "secrets_kept": app.secrets_kept.name(),
        "stalwart_admin_url": app.stalwart_admin_url,
    }))
}
