//! The Host check, against DNS rebinding.

use axum::http::HeaderMap;

use super::{Own, Refusal, header, lowered};

/// Block DNS rebinding: the Host must name this server, and an Origin, when sent, must be its own. A page on a
/// rebound name reaches 127.0.0.1 with its own Host, so without this it could read the mailbox and the page's CSRF
/// token. By the public name, the Origin must be its https one; by a loopback name, a loopback one.
pub fn refuse_host(headers: &HeaderMap, own: &Own) -> Option<Refusal> {
    let host = lowered(headers, "host");
    let own_host = own.is_own_host(&host);
    let foreign_origin =
        header(headers, "origin").is_some_and(|o| !o.is_empty() && !own.is_origin_of(&host, &o.to_ascii_lowercase()));
    if !own_host || foreign_origin {
        return Some(Refusal { status: 403, error: "bad host/origin" });
    }
    None
}
