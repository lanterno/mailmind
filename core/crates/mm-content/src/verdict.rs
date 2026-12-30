//! Whether a message that says it is from the reader's own domain is, on the word of the mail server that took it in.
//!
//! Anyone can write a colleague's address in a From. A mail server that checks what other servers bring it writes what
//! it found above everything the message came with: its own Received, and under it an Authentication-Results
//! (RFC 8601) that bears its name. What the sender wrote of the kind is below those, so only the first is read, and
//! only right under the first Received. A message with neither was given to the server by someone signed in to it: no
//! server passes another's message on without a Received of its own (RFC 5321, 4.4).
//!
//! That holds for a server known to write its verdict on every message from outside, as an install's Stalwart does. Of
//! one that may not, a forged verdict could be the first there is, so nothing here is asked of any other.

/// What the server's word comes to, for a message from the reader's own domain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnDomain {
    /// It is: DMARC passed for the domain, or someone signed in to the server sent it.
    Confirmed,
    /// It came from outside, and DMARC didn't pass: it may be anyone's.
    Unconfirmed,
}

/// The word of `server`, by the name it signs its verdicts with, on `raw`, whose From is `from_addr`: None when that
/// isn't an address at `own`, or when nothing on the message is the server's to say.
pub fn own_domain(raw: &[u8], from_addr: &str, own: &str, server: &str) -> Option<OwnDomain> {
    let (_, domain) = from_addr.rsplit_once('@')?;
    if own.is_empty() || !domain.eq_ignore_ascii_case(own) {
        return None;
    }
    let mut received = false;
    for (name, value) in headers(raw) {
        if name.eq_ignore_ascii_case("authentication-results") {
            let mut said = statements(&value).into_iter();
            // The server's name, and maybe the version of what follows.
            let by = said.next().unwrap_or_default();
            if !by.split_whitespace().next().is_some_and(|by| by.eq_ignore_ascii_case(server)) {
                return None;
            }
            return Some(if passed(said, own) { OwnDomain::Confirmed } else { OwnDomain::Unconfirmed });
        }
        if name.eq_ignore_ascii_case("received") {
            if received {
                return None;
            }
            received = true;
        }
    }
    (!received).then_some(OwnDomain::Confirmed)
}

/// Whether DMARC passed for `own` in the statements of a verdict. Every statement on DMARC must say so: a verdict quotes
/// the envelope's sender, whom the sender names, so one more could be of their making, but never one fewer.
fn passed(said: impl Iterator<Item = String>, own: &str) -> bool {
    let mut passes = 0;
    for statement in said {
        let mut words = statement.split_whitespace();
        let Some((method, result)) = words.next().and_then(|word| word.split_once('=')) else { continue };
        // A method may carry its version: dmarc/1.
        if !method.split('/').next().is_some_and(|method| method.eq_ignore_ascii_case("dmarc")) {
            continue;
        }
        let from =
            words.filter_map(|word| word.split_once('=')).find(|(name, _)| name.eq_ignore_ascii_case("header.from"));
        if !result.eq_ignore_ascii_case("pass") || !from.is_some_and(|(_, from)| from.eq_ignore_ascii_case(own)) {
            return false;
        }
        passes += 1;
    }
    passes > 0
}

/// A verdict's statements, split at each `;` that is in no comment and no quoted text, the comments left out.
fn statements(value: &str) -> Vec<String> {
    let mut said = vec![String::new()];
    let (mut comments, mut quoted, mut escaped) = (0usize, false, false);
    for c in value.chars() {
        let last = said.len() - 1;
        if escaped {
            escaped = false;
            if comments == 0 {
                said[last].push(c);
            }
            continue;
        }
        match c {
            '\\' if quoted || comments > 0 => escaped = true,
            '"' if comments == 0 => {
                quoted = !quoted;
                said[last].push(c);
            }
            '(' if !quoted => comments += 1,
            ')' if !quoted && comments > 0 => comments -= 1,
            ';' if !quoted && comments == 0 => said.push(String::new()),
            _ if comments == 0 => said[last].push(c),
            _ => {}
        }
    }
    said
}

/// A message's header fields from the top, each unfolded.
fn headers(raw: &[u8]) -> impl Iterator<Item = (String, String)> {
    let mut lines = raw.split(|b| *b == b'\n').map(|line| line.strip_suffix(b"\r").unwrap_or(line)).peekable();
    std::iter::from_fn(move || {
        loop {
            let line = lines.next().filter(|line| !line.is_empty())?;
            let mut field = String::from_utf8_lossy(line).into_owned();
            while let Some(more) = lines.next_if(|line| matches!(line.first(), Some(b' ' | b'\t'))) {
                field.push(' ');
                field.push_str(String::from_utf8_lossy(more).trim_start());
            }
            if let Some((name, value)) = field.split_once(':') {
                return Some((name.trim_end().to_owned(), value.trim().to_owned()));
            }
        }
    })
}
