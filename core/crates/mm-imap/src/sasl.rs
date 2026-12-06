//! A login with a token in place of a password: AUTHENTICATE OAUTHBEARER (RFC 7628), or Google's and Microsoft's
//! XOAUTH2 where a server offers only that, as a webmail install's Stalwart offers both.
//!
//! The token goes in the initial response: on AUTHENTICATE's own line where the server offers SASL-IR (RFC 4959),
//! else after its first `+`. A server that refuses the token sends a second `+`, an error challenge, which is answered
//! with the dummy response its mechanism names before its tagged NO comes. Every buffer that held the token is zeroed
//! once sent, and a user or a token holding a line break, a NUL or SASL's separator (`\x01`) is never sent.

use std::io;

use crate::session::{Answer, Connection, Error};
use crate::wire::Piece;

/// The mechanism a token goes by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bearer {
    /// RFC 7628's, which a server names `AUTH=OAUTHBEARER`.
    OAuthBearer,
    /// Google's and Microsoft's own, `AUTH=XOAUTH2`.
    XOAuth2,
}

impl Bearer {
    /// The mechanism's name, as AUTHENTICATE sends it.
    pub fn name(self) -> &'static str {
        match self {
            Bearer::OAuthBearer => "OAUTHBEARER",
            Bearer::XOAuth2 => "XOAUTH2",
        }
    }

    /// The mechanism a server listing `capabilities` (in upper case) takes a token by: OAUTHBEARER where it offers
    /// it, else XOAUTH2, else none.
    pub(crate) fn offered(capabilities: &[String]) -> Option<Bearer> {
        let offers = |name: &str| capabilities.iter().any(|c| c.strip_prefix("AUTH=") == Some(name));
        [Bearer::OAuthBearer, Bearer::XOAuth2].into_iter().find(|bearer| offers(bearer.name()))
    }

    /// The initial response, base64'd: `n,a=<user>,\x01auth=Bearer <token>\x01\x01` for OAUTHBEARER (the user with
    /// `,` and `=` written `=2C` and `=3D`, RFC 5801), `user=<user>\x01auth=Bearer <token>\x01\x01` for XOAUTH2.
    pub(crate) fn initial_response(self, user: &str, token: &str) -> Result<Vec<u8>, Error> {
        let unsendable = |s: &str| s.is_empty() || s.contains(['\r', '\n', '\0', '\x01']);
        if unsendable(user) || unsendable(token) {
            return Err(Error::Refused("Unsendable"));
        }
        let mut said = Vec::with_capacity(32 + user.len() * 3 + token.len());
        match self {
            Bearer::OAuthBearer => {
                said.extend_from_slice(b"n,a=");
                for byte in user.bytes() {
                    match byte {
                        b',' => said.extend_from_slice(b"=2C"),
                        b'=' => said.extend_from_slice(b"=3D"),
                        _ => said.push(byte),
                    }
                }
                said.extend_from_slice(b",\x01");
            }
            Bearer::XOAuth2 => {
                said.extend_from_slice(b"user=");
                said.extend_from_slice(user.as_bytes());
                said.push(0x01);
            }
        }
        said.extend_from_slice(b"auth=Bearer ");
        said.extend_from_slice(token.as_bytes());
        said.extend_from_slice(b"\x01\x01");
        let encoded = base64(&said);
        said.fill(0);
        Ok(encoded)
    }

    /// What answers an error challenge: OAUTHBEARER's `%x01` (RFC 7628 3.2.3), and XOAUTH2's empty response.
    fn dummy(self) -> &'static [u8] {
        match self {
            Bearer::OAuthBearer => b"AQ==",
            Bearer::XOAuth2 => b"",
        }
    }
}

impl Connection {
    /// AUTHENTICATE by `bearer` with `response`, its initial response already base64'd: on the command's line where
    /// `initial` (the server offers SASL-IR), else once the server asks for it. Then read to the tagged answer, an
    /// error challenge answered on the way. The server closing the connection rather than answering, once the token
    /// has gone, is a refusal of the token, as Stalwart's is for an account that is disabled or gone:
    /// `LoginTokenRefused`, as a NO is. Any other connection lost, or one lost before the token went, is lost.
    pub(crate) fn sasl_exchange(&mut self, bearer: Bearer, response: &[u8], initial: bool) -> Result<Answer, Error> {
        let tag = self.next_tag();
        let mut line = Vec::with_capacity(tag.len() + 32 + response.len());
        line.extend_from_slice(tag.as_bytes());
        line.extend_from_slice(b" AUTHENTICATE ");
        line.extend_from_slice(bearer.name().as_bytes());
        if initial {
            line.push(b' ');
            line.extend_from_slice(response);
        }
        let sent = self.wire.send(&line);
        line.fill(0);
        sent.map_err(|e| Error::from(mm_net::lost(&e)))?;
        let mut untagged = Vec::new();
        let mut waiting = if initial { None } else { Some(response) };
        let mut challenged = false;
        loop {
            let token_sent = waiting.is_none();
            let said = self.wire.response().map_err(|e| closed(&e, token_sent))?;
            let Some(Piece::Text(first)) = said.first() else {
                return Err(Error::Unreachable("ProtocolError"));
            };
            if let Some(rest) = first.strip_prefix(&tag).and_then(|r| r.strip_prefix(' ')) {
                let (status, text) = rest.split_once(' ').unwrap_or((rest, ""));
                return Ok(Answer::new(untagged, status.to_ascii_uppercase(), text.to_owned(), first.clone()));
            }
            if first.starts_with('+') {
                let answer = match waiting.take() {
                    Some(response) => response,
                    None if !challenged => {
                        challenged = true;
                        bearer.dummy()
                    }
                    None => return Err(Error::Unreachable("ProtocolError")),
                };
                self.wire.send(answer).map_err(|e| Error::from(mm_net::lost(&e)))?;
                continue;
            }
            if crate::list::strip_prefix_ignoring_case(first, "* BYE").is_some() {
                return Err(Error::Unreachable("Abort"));
            }
            untagged.push(said);
        }
    }
}

/// What a server's NO or BAD to AUTHENTICATE, with the rest of its line `said`, comes to: the token refused, unless
/// the server says it can't for now ([UNAVAILABLE], RFC 5530), which is no word on the token.
pub(crate) fn refused(said: &str) -> Error {
    if said.to_ascii_lowercase().contains("[unavailable]") {
        Error::Unreachable("LoginUnavailable")
    } else {
        Error::Unreachable("LoginTokenRefused")
    }
}

/// A connection lost while waiting for AUTHENTICATE's answer: the token refused where the server closed it once the
/// token had gone (`token_sent`), as Stalwart does for an account that can't log in; else lost, as any is, a reset
/// or a close before the token went among them.
fn closed(e: &io::Error, token_sent: bool) -> Error {
    if token_sent && e.kind() == io::ErrorKind::UnexpectedEof {
        Error::Unreachable("LoginTokenRefused")
    } else {
        mm_net::lost(e).into()
    }
}

/// Standard base64, padded (RFC 4648), as bytes that can be zeroed once sent.
fn base64(data: &[u8]) -> Vec<u8> {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], chunk.get(1).copied().unwrap_or(0), chunk.get(2).copied().unwrap_or(0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            out.push(if i <= chunk.len() { ALPHABET[((n >> shift) & 63) as usize] } else { b'=' });
        }
    }
    out
}
