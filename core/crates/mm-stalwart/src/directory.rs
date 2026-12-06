//! The people an install has, as Stalwart lists them to the read-only API key over JMAP on the back channel.
//!
//! A listing is walked page by page: `x:Account/query` at a position, `PAGE` ids at a time with the total counted, and
//! `x:Account/get` of that page's ids in the same request. It stops once the first page's total is reached. There is
//! no `/changes`: each listing is a full one, and it says whether it is `complete`. A page shorter than it should be, a
//! total that moves during the walk, an id listed twice, or an account the answer can't be read for makes a listing
//! incomplete, and so does a `queryState` that moves between pages (an account made and another deleted leave the total
//! as it was, and can move one the walk hasn't reached behind its position): what it holds is then only part of the
//! install. An error anywhere, refused or unreachable, answers
//! the error and no part of the listing.
//!
//! Only accounts of the `User` kind are people; groups and the rest are left out. A person is an admin when their
//! roles are Stalwart's built-in Admin role (`{"@type":"Admin"}`), and only then: no individual `sys*` permission and no
//! custom role counts. A person is disabled when their own permissions take away `authenticate`, as Stalwart's admin
//! does to stop a person signing in.
//!
//! The API key never prints and is wiped when dropped; an error names only its class and a fixed reason, and a person
//! prints as `Person { .. }`.

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use mm_kernel::seams::{Outside, Secret};
use mm_net::http::{self, Endpoint, Response};
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use crate::oidc::Issuer;

/// How many accounts one page asks for.
pub const PAGE: u64 = 100;
/// The longest one page's exchange may take, connecting to reading the whole answer.
pub const TIMEOUT: Duration = Duration::from_secs(20);
/// What JMAP is asked to speak: its core and Stalwart's own objects.
const USING: [&str; 2] = ["urn:ietf:params:jmap:core", "urn:stalwart:jmap"];
/// What is read of each account.
const PROPERTIES: [&str; 6] = ["@type", "emailAddress", "roles", "permissions", "usedDiskQuota", "quotas"];
/// Stalwart's alphabet for an id: an id is a number, five bits a letter, the most significant first.
const ID_ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz792013";

/// Why there is no listing, by its class, with a fixed reason that never holds what was sent or answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirectoryError {
    /// Stalwart wasn't reached, or answered that it couldn't serve the request now: asking again later may help.
    Unreachable(&'static str),
    /// Stalwart refused the key or the request, or answered what can't be read: asking again won't help.
    Refused(&'static str),
}

impl fmt::Display for DirectoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DirectoryError::Unreachable(why) => write!(f, "the mail server's directory wasn't reached ({why})"),
            DirectoryError::Refused(why) => write!(f, "the mail server's directory refused the listing ({why})"),
        }
    }
}

impl std::error::Error for DirectoryError {}

/// One person of the install.
#[derive(Clone, PartialEq, Eq)]
pub struct Person {
    /// Who the person is to the OpenID provider: the `sub` its tokens name, the account's id as a decimal number.
    pub sub: String,
    pub email: String,
    /// Whether their roles are Stalwart's built-in Admin role.
    pub admin: bool,
    /// Whether they may no longer sign in.
    pub disabled: bool,
    /// Bytes their mail takes.
    pub used: u64,
    /// The most bytes their mail may take, when the account has a limit of its own.
    pub quota: Option<u64>,
}

impl fmt::Debug for Person {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Person { .. }")
    }
}

/// The people as one walk found them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing {
    pub people: Vec<Person>,
    /// Whether the walk saw every account the total promised, and the total and the query's state held still while
    /// it walked.
    pub complete: bool,
}

/// Stalwart's directory, reached with the read-only API key on the back channel.
pub struct Directory {
    jmap: Endpoint,
    key: Secret,
    outside: Arc<dyn Outside>,
}

impl fmt::Debug for Directory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Directory").field("jmap", &self.jmap).finish_non_exhaustive()
    }
}

impl Directory {
    /// The directory of the Stalwart `issuer` names, its JMAP endpoint (`/jmap/` on the issuer's origin) moved onto the
    /// back channel, asked with `key`.
    pub fn new(issuer: &Issuer, key: Secret, outside: Arc<dyn Outside>) -> Result<Directory, DirectoryError> {
        if key.expose().is_empty() || key.expose().bytes().any(|b| !b.is_ascii_graphic()) {
            return Err(DirectoryError::Refused("key_text"));
        }
        let url = format!("{}/jmap/", issuer.issuer().trim_end_matches('/'));
        let jmap = issuer.back(&url).ok_or(DirectoryError::Refused("jmap_url"))?;
        Ok(Directory { jmap, key, outside })
    }

    /// The JMAP endpoint, on the back channel.
    pub fn jmap_endpoint(&self) -> &Endpoint {
        &self.jmap
    }

    /// Every person, page by page until the first page's total is reached.
    pub fn list(&self) -> Result<Listing, DirectoryError> {
        let mut people = Vec::new();
        let mut seen = HashSet::new();
        let mut complete = true;
        let mut position = 0u64;
        let mut total = None;
        let mut state = None;
        loop {
            let page = self.page(position)?;
            let expected = *total.get_or_insert(page.total);
            if page.total != expected || *state.get_or_insert_with(|| page.state.clone()) != page.state {
                complete = false;
                break;
            }
            for id in &page.ids {
                if !seen.insert(id.clone()) {
                    complete = false;
                }
            }
            if !page.whole {
                complete = false;
            }
            people.extend(page.people);
            position += page.ids.len() as u64;
            if position >= expected {
                break;
            }
            if (page.ids.len() as u64) < PAGE {
                // Short of the total, and a page that stopped before its limit: the rest was never listed.
                complete = false;
                break;
            }
        }
        if seen.len() as u64 != total.unwrap_or(0) {
            complete = false;
        }
        Ok(Listing { people, complete })
    }

    /// One page: the ids at `position`, the total, and the people among them.
    fn page(&self, position: u64) -> Result<Page, DirectoryError> {
        let body = json!({
            "using": USING,
            "methodCalls": [
                ["x:Account/query", {"position": position, "limit": PAGE, "calculateTotal": true}, "q"],
                ["x:Account/get", {
                    "#ids": {"resultOf": "q", "name": "x:Account/query", "path": "/ids"},
                    "properties": PROPERTIES,
                }, "g"],
            ],
        })
        .to_string();
        let bearer = Zeroizing::new(format!("Bearer {}", self.key.expose()));
        let headers =
            [("Authorization", bearer.as_str()), ("Content-Type", "application/json"), ("Accept", "application/json")];
        // JMAP's endpoint is the directory `/jmap/`, its slash kept.
        let path = format!("{}/", self.jmap.base);
        let request =
            Zeroizing::new(http::request("POST", &path, &self.jmap.host_header(), &headers, Some(body.as_bytes())));
        let response = self.send(&request)?;
        match response.status {
            200 => {}
            401 | 403 => return Err(DirectoryError::Refused("key_refused")),
            429 | 500.. => return Err(DirectoryError::Unreachable("ServerError")),
            _ => return Err(DirectoryError::Refused("jmap_status")),
        }
        read_page(&response.body)
    }

    fn send(&self, request: &[u8]) -> Result<Response, DirectoryError> {
        self.outside.reach(&self.jmap.host).map_err(|_| DirectoryError::Unreachable("Refused"))?;
        self.jmap.send(request, TIMEOUT).map_err(|lost| DirectoryError::Unreachable(lost.0))
    }
}

/// One page read.
struct Page {
    ids: Vec<String>,
    total: u64,
    /// The query's `queryState`, None when the answer gave none.
    state: Option<String>,
    people: Vec<Person>,
    /// Whether every id the page listed was read, and every account read could be.
    whole: bool,
}

/// A JMAP answer to one page's request.
fn read_page(body: &[u8]) -> Result<Page, DirectoryError> {
    let answer: Value = serde_json::from_slice(body).map_err(|_| DirectoryError::Refused("jmap_answer"))?;
    let responses =
        answer.get("methodResponses").and_then(Value::as_array).ok_or(DirectoryError::Refused("jmap_answer"))?;
    let query = method(responses, "x:Account/query", "q")?;
    let got = method(responses, "x:Account/get", "g")?;

    let total = query.get("total").and_then(Value::as_u64).ok_or(DirectoryError::Refused("query_total"))?;
    let state = query.get("queryState").and_then(Value::as_str).map(str::to_owned);
    let ids: Vec<String> = query
        .get("ids")
        .and_then(Value::as_array)
        .ok_or(DirectoryError::Refused("query_ids"))?
        .iter()
        .map(|id| id.as_str().map(str::to_owned).ok_or(DirectoryError::Refused("query_ids")))
        .collect::<Result<_, _>>()?;
    let listed = got.get("list").and_then(Value::as_array).ok_or(DirectoryError::Refused("get_list"))?;
    let not_found = got.get("notFound").and_then(Value::as_array).map_or(0, Vec::len);

    let mut whole = not_found == 0 && listed.len() == ids.len();
    let mut people = Vec::new();
    for account in listed {
        match read_account(account, &ids) {
            Read::Person(person) => people.push(person),
            Read::NotAPerson => {}
            Read::Unreadable => whole = false,
        }
    }
    Ok(Page { ids, total, state, people, whole })
}

/// The arguments of the answer to the call tagged `tag`, which must be `name`'s; an error in its place is the error.
fn method<'a>(responses: &'a [Value], name: &str, tag: &str) -> Result<&'a Map<String, Value>, DirectoryError> {
    let found = responses
        .iter()
        .filter_map(Value::as_array)
        .find(|r| r.get(2).and_then(Value::as_str) == Some(tag))
        .ok_or(DirectoryError::Refused("jmap_answer"))?;
    let arguments = found.get(1).and_then(Value::as_object).ok_or(DirectoryError::Refused("jmap_answer"))?;
    match found.first().and_then(Value::as_str) {
        Some(n) if n == name => Ok(arguments),
        Some("error") => Err(method_error(arguments)),
        _ => Err(DirectoryError::Refused("jmap_answer")),
    }
}

/// A JMAP method error, by its type (RFC 8620, 3.6.2).
fn method_error(arguments: &Map<String, Value>) -> DirectoryError {
    match arguments.get("type").and_then(Value::as_str) {
        Some("serverUnavailable" | "serverFail") => DirectoryError::Unreachable("ServerError"),
        Some("forbidden" | "accountNotFound" | "accountNotSupportedByMethod" | "accountReadOnly") => {
            DirectoryError::Refused("key_refused")
        }
        _ => DirectoryError::Refused("method_error"),
    }
}

enum Read {
    Person(Person),
    NotAPerson,
    Unreadable,
}

/// One account of `x:Account/get`'s list, which must be one of the page's `ids`.
fn read_account(account: &Value, ids: &[String]) -> Read {
    let Some(account) = account.as_object() else { return Read::Unreadable };
    let text = |name: &str| account.get(name).and_then(Value::as_str);
    let Some(id) = text("id").filter(|id| ids.iter().any(|i| i == id)) else { return Read::Unreadable };
    match text("@type") {
        Some("User") => {}
        Some(_) => return Read::NotAPerson,
        None => return Read::Unreadable,
    }
    let (Some(sub), Some(email)) = (sub_of(id), text("emailAddress").filter(|e| e.contains('@'))) else {
        return Read::Unreadable;
    };
    let admin = match account.get("roles").and_then(Value::as_object) {
        Some(roles) => roles.get("@type").and_then(Value::as_str) == Some("Admin"),
        None => return Read::Unreadable,
    };
    let Some(disabled) = account.get("permissions").and_then(Value::as_object).and_then(disabled) else {
        return Read::Unreadable;
    };
    let Some(used) = account.get("usedDiskQuota").and_then(Value::as_u64) else { return Read::Unreadable };
    let quota = match account.get("quotas") {
        None | Some(Value::Null) => None,
        Some(Value::Object(quotas)) => match quotas.get("maxDiskQuota") {
            None | Some(Value::Null) => None,
            Some(limit) => match limit.as_u64() {
                Some(limit) => Some(limit),
                None => return Read::Unreadable,
            },
        },
        Some(_) => return Read::Unreadable,
    };
    Read::Person(Person { sub, email: email.to_owned(), admin, disabled, used, quota })
}

/// Whether an account's own permissions keep it from signing in: `authenticate` taken away (`Merge`), or not given
/// back among permissions that replace every inherited one (`Replace`). None for a shape this doesn't know.
fn disabled(permissions: &Map<String, Value>) -> Option<bool> {
    let holds = |name: &str| match permissions.get(name) {
        None | Some(Value::Null) => Some(false),
        Some(Value::Object(set)) => Some(set.get("authenticate").is_some_and(|v| v.as_bool() == Some(true))),
        Some(Value::Array(list)) => Some(list.iter().any(|v| v.as_str() == Some("authenticate"))),
        Some(_) => None,
    };
    match permissions.get("@type").and_then(Value::as_str)? {
        "Inherit" => Some(false),
        "Merge" => holds("disabledPermissions"),
        "Replace" => Some(holds("disabledPermissions")? || !holds("enabledPermissions")?),
        _ => None,
    }
}

/// The `sub` Stalwart's tokens name for the account `id`: the number the id spells, in decimal. None for an id that
/// isn't one.
pub fn sub_of(id: &str) -> Option<String> {
    if id.is_empty() || id.len() > 13 {
        return None;
    }
    let mut number: u64 = 0;
    for byte in id.bytes() {
        let digit = ID_ALPHABET.iter().position(|&c| c == byte)?;
        number = number.checked_mul(32)?.checked_add(digit as u64)?;
    }
    Some(number.to_string())
}
