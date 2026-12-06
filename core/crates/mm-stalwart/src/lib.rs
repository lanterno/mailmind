//! The network: the webmail's sign-in through Stalwart, the mail server an install runs beside it, on mm-net.
//!
//! `oidc` is Stalwart's OpenID provider as the webmail signs a person in through it: discovery on the back channel,
//! the browser's endpoints on the issuer's public name, the code's exchange and a refresh, userinfo, and the ID
//! token's checks (ES256 only).

pub mod oidc;
