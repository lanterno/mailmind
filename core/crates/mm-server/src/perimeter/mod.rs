//! The perimeter: what a request must pass before any route runs.
//!
//! Each check reads only the request's headers, by name whatever their case, and the values passed in, and answers a
//! `Refusal`, or None when the request may go on. Every request reaches 127.0.0.1, so the danger is another page in
//! the browser:
//! - a page on a rebound name, which reaches this server with its own Host (`refuse_host`);
//! - another site's no-cors GET, an `<img>`, which carries this server's Host and no Origin (`refuse_cross_site`);
//! - another site's POST, which can't carry the page's CSRF token or its Origin (`refuse_mutation`).
//!
//! The API answers only the page's own requests, which browsers mark `Sec-Fetch-Site: same-origin`. Every answer, a
//! refusal included, carries the headers `answer_headers` names, and the page the policy `page_policy` writes (the
//! webmail's, `webmail_page_policy`, lets its Sign out form go on to the provider).
//!
//! A server with a public name (`Own::with_public`) is reached by it through a proxy on this machine that holds its
//! TLS: a request by that name must say so in its Host, and its Origin, when sent, must be `https://` and the name.
//! Its answers carry `public_name_headers` too: HSTS, and on the page no-store.
//!
//! The CSRF token a request is checked against is the one its `Guard` names (`serve::answer_with`): this run's for
//! the page on 127.0.0.1, a session's once someone signs in. The serve layer puts it in the request's extensions as a
//! `Token`, and a route that writes it into the page or reads it reads it there (`token`), never the App's own.

mod csp;
mod csrf;
mod fetch_metadata;
mod headers;
mod host;
mod limits;
mod own;

use axum::http::{Extensions, HeaderMap};
use mm_kernel::errors::Fault;

pub use csp::{page_policy, webmail_page_policy};
pub use csrf::{refuse_mutation, token_matches};
pub use fetch_metadata::{NAVIGABLE, is_api, refuse_cross_site};
pub use headers::{add_answer_headers, answer_headers, public_name_headers};
pub use host::refuse_host;
pub use limits::refuse_body;
pub use own::{Own, PublicName};

/// The CSRF token the request was checked against, which the serve layer puts in its extensions.
#[derive(Clone, Debug)]
pub struct Token(pub String);

/// The CSRF token the request carries in its extensions. A request that skipped the serve layer carries none, and is
/// refused: there is no fallback to the App's own token.
pub fn token(extensions: &Extensions) -> Result<&str, Fault> {
    extensions.get::<Token>().map(|Token(token)| token.as_str()).ok_or(Fault::new("NoCsrfToken"))
}

/// What a check answers when a request may not go on: its status, and what a person is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub status: u16,
    pub error: &'static str,
}

/// A header's value: the first by that name, whatever its case, as its bytes.
fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a [u8]> {
    headers.get(name).map(|v| v.as_bytes())
}

/// A header's value in lowercase, "" when absent. Only ASCII letters change: none of Latin-1's others lowers into
/// ASCII, and every value it is compared with is ASCII.
fn lowered(headers: &HeaderMap, name: &str) -> Vec<u8> {
    header(headers, name).unwrap_or_default().to_ascii_lowercase()
}

/// A GET (or HEAD) must name this server and come from its page.
pub fn refuse_get(path: &str, headers: &HeaderMap, own: &Own) -> Option<Refusal> {
    refuse_host(headers, own).or_else(|| refuse_cross_site(headers, path))
}

/// Any other method: the size cap first, then the host, where it came from, the token and the Origin.
pub fn refuse_post(path: &str, headers: &HeaderMap, own: &Own, token: &str, cap: u64) -> Option<Refusal> {
    refuse_body(headers, cap).or_else(|| refuse_mutation(path, headers, own, token))
}

/// This run's CSRF token, which the page carries and every POST must: 32 bytes from the operating system's random
/// source, in URL-safe base64 without padding. A restart changes it.
pub fn new_token() -> Result<String, getrandom::Error> {
    let mut drawn = [0u8; 32];
    getrandom::fill(&mut drawn)?;
    Ok(base64_url(&drawn))
}

fn base64_url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | (u32::from(b) << (16 - 8 * i)));
        for i in 0..=chunk.len() {
            out.push(char::from(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize]));
        }
    }
    out
}
