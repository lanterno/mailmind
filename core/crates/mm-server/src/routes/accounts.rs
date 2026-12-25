//! The accounts' routes. Each action names its path, so one that isn't an action is no route.
//!
//! Accounts words its own refusals, and the page shows them, so a field one of them judges is taken as it came
//! (`taken`): a schema's `bad request` would swallow the sentence.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, Method, Response, Uri};
use axum::routing::{get, post};
use mm_accounts::connections::Trusted;
use mm_accounts::credential;
use mm_accounts::sign_in::SignInWith;
use mm_kernel::errors::Problem;
use mm_kernel::events::{Events as _, Topic};
use serde_json::{Map, Value, json};

use crate::app::App;
use crate::body::{Fields, kind};

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/accounts", get(listed))
        .route("/api/account-health", get(account_health))
        .route("/api/accounts/preset", get(preset))
        .route("/api/accounts/test", post(test))
        .route("/api/accounts/trust-cert", post(trust_cert))
        .route("/api/accounts/add", post(add))
        .route("/api/accounts/edit", post(edit))
        .route("/api/accounts/delete", post(delete))
        .route("/api/accounts/sign-in", get(sign_in_stands).post(sign_in))
        .route("/api/accounts/sign-in/end", post(sign_in_end))
}

/// Every account as the API may show it, the default signature, and when this was said.
async fn listed(State(app): State<Arc<App>>, method: Method, uri: Uri) -> Response<Body> {
    super::run(&app, &method, &uri, |app| app.directory.listed()).await
}

/// How each account stands: its last sync that worked and its last that failed, and how its sync stands now.
async fn account_health(State(app): State<Arc<App>>, method: Method, uri: Uri) -> Response<Body> {
    super::run(&app, &method, &uri, |app| app.health.answer()).await
}

/// The preset an address's account takes: Gmail's for Google's own domains, offered where the domain's MX records name
/// Google's servers. With `host`, the provider whose IMAP server it is comes first, as a test's words find it.
async fn preset(State(app): State<Arc<App>>, method: Method, uri: Uri) -> Response<Body> {
    let query = super::reading::query(&uri);
    let (host, email) = (query.text("host").map(str::to_owned), query.text("email").map(str::to_owned));
    super::run(&app, &method, &uri, move |app| app.presets.preset_at(host.as_deref(), email.as_deref())).await
}

/// Try a saved account's login at its saved server, or a draft's where it was typed (`TryBody`).
async fn test(State(app): State<Arc<App>>, method: Method, uri: Uri, headers: HeaderMap, body: Body) -> Response<Body> {
    let asked = match crate::body::object(uri.path(), &headers, body).await {
        Ok(body) => tried(&body),
        Err(refused) => return *refused,
    };
    super::run(&app, &method, &uri, move |app| app.connections.test(&asked?)).await
}

/// Trust the account's servers again, and sync it if it is enabled, which pins the certificate it meets now
/// (`NamesAnAccount`).
async fn trust_cert(
    State(app): State<Arc<App>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response<Body> {
    let asked = match crate::body::object(uri.path(), &headers, body).await {
        Ok(body) => names_an_account(&body),
        Err(refused) => return *refused,
    };
    super::run(&app.clone(), &method, &uri, move |held| {
        let asked = asked?;
        match held.connections.trust_cert(asked.get("email").and_then(Value::as_str))? {
            Trusted::SyncAgain(email) => {
                let account = held.syncing.retry(Some(&email))?;
                held.logins.forget(&account);
                let (syncing, named) = (held.syncing.clone(), BTreeSet::from([account.clone()]));
                app.work.spawn(move || syncing.sync_guarded(Some(named)));
                Ok(json!({"ok": true, "account": account}))
            }
            Trusted::Waits(email) => Ok(json!({"ok": true, "account": email})),
        }
    })
    .await
}

/// Add an account (`AccountBody`).
async fn add(State(app): State<Arc<App>>, method: Method, uri: Uri, headers: HeaderMap, body: Body) -> Response<Body> {
    let asked = match crate::body::object(uri.path(), &headers, body).await {
        Ok(body) => account_body(&body),
        Err(refused) => return *refused,
    };
    super::run(&app, &method, &uri, move |app| app.connections.add(&asked?)).await
}

/// Change what the body names of an account (`AccountBody`).
async fn edit(State(app): State<Arc<App>>, method: Method, uri: Uri, headers: HeaderMap, body: Body) -> Response<Body> {
    let asked = match crate::body::object(uri.path(), &headers, body).await {
        Ok(body) => account_body(&body),
        Err(refused) => return *refused,
    };
    super::run(&app, &method, &uri, move |app| app.connections.edit(&asked?)).await
}

/// Remove an account, and its own Keychain item, and with `delete_mail` what this Mac keeps of its mail (`RemoveBody`).
/// Its mail has left every list then, and with `delete_mail` this Mac: the open tabs hear so as mail gone from a server
/// is told (`reconcile`, how many copies went), and the counts and the rail's badges are read again.
async fn delete(
    State(app): State<Arc<App>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response<Body> {
    let asked = match crate::body::object(uri.path(), &headers, body).await {
        Ok(body) => remove_body(&body),
        Err(refused) => return *refused,
    };
    super::run(&app, &method, &uri, move |app| {
        let removed = app.connections.delete(&asked?)?;
        app.stats.invalidate();
        if let Err(fault) = app.folders.invalidate(None) {
            mm_kernel::log::warning("accounts", "the rail's counts kept couldn't go", &[], Some(fault.class));
        }
        let pruned = removed.get("mail_deleted").cloned().unwrap_or_else(|| json!(0));
        let heard = json!({"account": removed["removed"], "pruned": pruned, "removed": true});
        app.events.publish(Topic::Reconcile, heard);
        Ok(removed)
    })
    .await
}

/// Begin signing in to an account with its provider (`SignInBody`): the page to send the browser to.
async fn sign_in(
    State(app): State<Arc<App>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response<Body> {
    let asked = match crate::body::object(uri.path(), &headers, body).await {
        Ok(body) => sign_in_body(&body),
        Err(refused) => return *refused,
    };
    super::run(&app, &method, &uri, move |app| {
        let (with, email) = asked?;
        app.sign_ins.begin(with, &email)
    })
    .await
}

/// How a sign-in stands.
async fn sign_in_stands(State(app): State<Arc<App>>, method: Method, uri: Uri) -> Response<Body> {
    let id = super::reading::query(&uri).text("id").map(str::to_owned);
    super::run(&app, &method, &uri, move |app| app.sign_ins.stands(&id.ok_or_else(Problem::bad_request)?)).await
}

/// Give a sign-in up (`SignInNamed`). One that is over already is as asked.
async fn sign_in_end(
    State(app): State<Arc<App>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response<Body> {
    let asked = match crate::body::object(uri.path(), &headers, body).await {
        Ok(body) => body.required("id", kind::text),
        Err(refused) => return *refused,
    };
    super::run(&app, &method, &uri, move |app| {
        app.sign_ins.end(asked?.as_str().unwrap_or_default());
        Ok(json!({"ok": true}))
    })
    .await
}

/// `SignInBody`: the provider, and the address to sign in to.
fn sign_in_body(body: &Fields) -> Result<(SignInWith, String), Problem> {
    let with = body.required("with", kind::text)?.as_str().and_then(SignInWith::from_id);
    let email = body.required("email", kind::text)?.as_str().map(str::to_owned);
    with.zip(email).ok_or_else(Problem::bad_request)
}

/// `NamesAnAccount`: an address, or null.
fn names_an_account(body: &Fields) -> Result<Map<String, Value>, Problem> {
    let mut dumped = Map::new();
    body.optional("email", kind::text, &mut dumped)?;
    Ok(dumped)
}

/// `RemoveBody`: the account to remove, and whether this Mac lets go of its mail too.
fn remove_body(body: &Fields) -> Result<Map<String, Value>, Problem> {
    let mut dumped = names_an_account(body)?;
    body.optional("delete_mail", kind::flag, &mut dumped)?;
    Ok(dumped)
}

/// `AccountDraft`: an account not saved yet, its endpoints and its credential loose, as the draft's use case words
/// what it can't take.
fn account_draft(body: &Fields) -> Result<Map<String, Value>, Problem> {
    let mut dumped = names_an_account(body)?;
    for name in ["type", "host", "port", "smtp_host", "smtp_port"] {
        body.optional(name, kind::any, &mut dumped)?;
    }
    for name in ["starttls", "strip_spaces", "smtp_starttls"] {
        body.optional(name, kind::flag, &mut dumped)?;
    }
    // Of a credential, what `credential_from` reads of one (`credential::GIVEN`), judged there. One that names none of
    // it says nothing, and an edit keeps the credential there is.
    body.optional("credential", |given| Some(body.picked_value(given, &credential::GIVEN)), &mut dumped)?;
    Ok(dumped)
}

/// `TryBody`: a saved account by its address, or else a draft, an object of `AccountDraft`'s fields.
fn tried(body: &Fields) -> Result<Map<String, Value>, Problem> {
    let mut dumped = names_an_account(body)?;
    let draft = |value: &Value| match value {
        Value::Object(draft) => account_draft(&body.nested(draft)).ok().map(Value::Object),
        _ => None,
    };
    body.optional("draft", draft, &mut dumped)?;
    Ok(dumped)
}

/// `AccountBody`: an account to add, or what an edit changes.
fn account_body(body: &Fields) -> Result<Map<String, Value>, Problem> {
    let mut dumped = account_draft(body)?;
    for name in ["alias", "signature", "trash"] {
        body.optional(name, kind::text, &mut dumped)?;
    }
    body.optional("disabled", kind::flag, &mut dumped)?;
    Ok(dumped)
}
