//! The network: the webmail's sign-in through Stalwart, the mail server an install runs beside it, on mm-net.
//!
//! `oidc` is Stalwart's OpenID provider as the webmail signs a person in through it: discovery on the back channel,
//! the browser's endpoints on the issuer's public name, the code's exchange and a refresh, userinfo, and the ID
//! token's checks (ES256 only).
//!
//! `directory` is the install's people as Stalwart lists them to the read-only API key over JMAP on the same back
//! channel: walked page by page to the total, each person's built-in Admin role, whether they may still sign in, and
//! the room their mail takes and may take.

pub mod directory;
pub mod oidc;
