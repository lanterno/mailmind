//! The network: an account's SMTP server, as the outbox delivers through it.
//!
//! `Server::connect` opens a connection through `Outside` and starts TLS on it (STARTTLS, or TLS from the first byte),
//! both `mm-net`'s, and hands back the server's certificate before anything names the account, so the caller can
//! check its pin; `login` with a password, or `login_bearer` with an OAuth access token, then gives a `Session`, which sends a message and tells a message that went out unanswered
//! from one that never went. What goes wrong is an `Error`: the step that failed and the server's codes, never its
//! words, with whether it refuses for good (`permanent`) and fixed words for it (`said`) on it. The conversation is
//! `Client`, over any stream, so it can be tested over a script. A server off this machine is verified on the roots
//! the system trusts; a loopback one's certificate, as Proton Bridge's must be, is pinned, and checked by the caller.

mod client;
mod error;
mod server;
mod wire;

pub use client::Client;
pub use error::Error;
pub use server::{Endpoint, Server, Session};
