//! A message once built, part by part, and its bytes as they are written, CRLF at each line's end, with each
//! multipart's boundary made when the part is written (`make_boundary`).

use super::fold::{self, Kind, Tok};
use super::parse;
use crate::spec::Draws;

/// A header's value, by the kind of header it is.
#[derive(Clone, Debug)]
pub(super) enum Value {
    /// Unstructured text, and a date, which folds as text does.
    Text(String),
    /// An address list, from (display name, addr-spec) pairs.
    Addresses(Vec<(String, String)>),
    /// An address list, as it was written.
    AddressText(String),
    /// One message id.
    MessageId(String),
    /// A list of message ids: In-Reply-To and References.
    MessageIds(String),
    /// MIME-Version, which says 1.0.
    MimeVersion,
    /// Content-Type: a MIME type and its parameters.
    ContentType { main: String, sub: String, params: Vec<(String, String)> },
    /// Content-Disposition: inline or attachment, and its parameters.
    Disposition { kind: String, params: Vec<(String, String)> },
    /// Content-Transfer-Encoding.
    Encoding(&'static str),
}

/// What a part holds below its headers.
#[derive(Clone, Debug)]
pub(super) enum Body {
    /// Text whose line ends are written as CRLF.
    Lines(String),
    /// Text written as it is, line ends and all.
    Raw(String),
    /// A multipart's parts.
    Parts(Vec<Part>),
    /// An attached message's bytes, which are parsed and written again (`rfc822::rewrite`).
    Message(Vec<u8>),
    /// `message/delivery-status` over bytes, which can't be written: the message is refused.
    Unwritable,
}

/// A part, or the message itself: its headers in order, and its body.
#[derive(Clone, Debug)]
pub(super) struct Part {
    pub headers: Vec<(&'static str, Value)>,
    pub body: Body,
}

/// A person as an address list names one, `name <local@domain>`: the addr-spec split at its last `@`, and the name or
/// the local part quoted where it holds a special character.
fn address(name: &str, spec: &str) -> String {
    let (local, domain) = spec.rsplit_once('@').unwrap_or(("", spec));
    let local = if local.chars().any(|c| (fold::SPECIALS.contains(c) && c != '.') || c == ' ' || c == '\t') {
        fold::quote_string(local)
    } else {
        local.to_owned()
    };
    let addr_spec = if !domain.is_empty() {
        format!("{local}@{domain}")
    } else if local.is_empty() {
        "<>".to_owned()
    } else {
        local
    };
    let name =
        if name.chars().any(|c| fold::SPECIALS.contains(c)) { fold::quote_string(name) } else { name.to_owned() };
    if name.is_empty() {
        return addr_spec;
    }
    let addr_spec = if addr_spec == "<>" { String::new() } else { addr_spec };
    format!("{name} <{addr_spec}>")
}

/// The tree of a MIME type or disposition: the text as one terminal.
fn token(text: &str) -> Tok {
    Tok::list(Kind::Token, vec![Tok::value(text, "mime-ttext")])
}

/// A MIME token: no blanks, no controls, none of `TSPECIALS`.
fn is_token(text: &str) -> bool {
    !text.is_empty()
        && !text.chars().any(|c| {
            (fold::SPECIALS.contains(c) && c != '.') || matches!(c, '/' | '?' | '=' | ' ' | '\t') || c.is_control()
        })
}

/// The tree a value parses into, by its kind.
fn tree(value: &Value) -> Tok {
    match value {
        Value::Text(text) => parse::get_unstructured(text),
        Value::Addresses(list) => {
            let decoded = list.iter().map(|(name, spec)| address(name, spec)).collect::<Vec<_>>().join(", ");
            parse::get_address_list(&decoded)
                .unwrap_or_else(|()| Tok::list(Kind::AddressList, vec![Tok::value(decoded, "utext")]))
        }
        Value::AddressText(text) => parse::get_address_list(text)
            .unwrap_or_else(|()| Tok::list(Kind::AddressList, vec![Tok::value(text.clone(), "utext")])),
        Value::MessageId(id) => parse::parse_message_id(id),
        Value::MessageIds(ids) => parse::parse_message_ids(ids),
        Value::MimeVersion => Tok::list(
            Kind::MimeVersion,
            vec![Tok::value("1", "digits"), Tok::value(".", "version-separator"), Tok::value("0", "digits")],
        ),
        Value::ContentType { main, sub, params } => {
            let mut parts = if is_token(main) && is_token(sub) {
                vec![token(main), Tok::value("/", "content-type-separator"), token(sub)]
            } else {
                vec![Tok::value(format!("{main}/{sub}"), "mime-ttext")]
            };
            if !params.is_empty() {
                parts.push(Tok::value(";", "parameter-separator"));
                parts.push(Tok::mime_parameters(params.clone()));
            }
            Tok::list(Kind::ContentType, parts)
        }
        Value::Disposition { kind, params } => {
            let mut parts = vec![token(kind)];
            if !params.is_empty() {
                parts.push(Tok::value(";", "parameter-separator"));
                parts.push(Tok::mime_parameters(params.clone()));
            }
            Tok::list(Kind::ContentDisposition, parts)
        }
        Value::Encoding(cte) => Tok::list(Kind::ContentTransferEncoding, vec![token(cte)]),
    }
}

/// A header folded: its lines, or the words a header whose text can't be ASCII, or that breaks a line, is refused in.
pub(super) fn header(name: &str, value: &Value) -> Result<String, String> {
    let value = tree(value);
    let mut parts =
        vec![Tok::list(Kind::HeaderLabel, vec![Tok::value(name, "header-name"), Tok::value(":", "header-sep")])];
    if !value.parts.is_empty() || value.kind == Kind::MimeParameters {
        parts.push(Tok::list(Kind::Cfws, vec![Tok::space(" ", "fws")]));
    }
    parts.push(value);
    let folded = fold::refold(&Tok::list(Kind::Header, parts));
    ascii(&folded)?;
    verify(folded.as_bytes())?;
    Ok(folded)
}

/// A folded header whose line ends each start a continuation, or the words one that doesn't is refused in.
pub(super) fn verify(folded: &[u8]) -> Result<(), String> {
    let inner = folded.strip_suffix(fold::LINESEP.as_bytes()).unwrap_or(folded);
    let bad = inner.windows(2).enumerate().any(|(at, pair)| match pair {
        [b'\r', b'\n'] => inner.get(at + 2).is_some_and(|c| *c != b' ' && *c != b'\t'),
        [b'\r', c] | [b'\n', c] => *c != b' ' && *c != b'\t',
        _ => false,
    });
    if bad {
        return Err(format!("folded header contains newline: {}", bytes_repr(folded)));
    }
    Ok(())
}

/// Bytes as a refusal shows them: `b` and quotes around them, a backslash, a tab and a line end escaped, and any other
/// byte that isn't printable ASCII as `\x` and two hex digits.
fn bytes_repr(bytes: &[u8]) -> String {
    let quote = if bytes.contains(&b'\'') && !bytes.contains(&b'"') { '"' } else { '\'' };
    let mut out = format!("b{quote}");
    for &b in bytes {
        match b {
            b'\\' => out.push_str("\\\\"),
            b'\t' => out.push_str("\\t"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b if char::from(b) == quote => {
                out.push('\\');
                out.push(quote);
            }
            b' '..=b'~' => out.push(char::from(b)),
            b => out.push_str(&format!("\\x{b:02x}")),
        }
    }
    out.push(quote);
    out
}

/// Whether `text` is all ASCII, or the words that say where it first isn't.
pub(super) fn ascii(text: &str) -> Result<(), String> {
    let chars: Vec<char> = text.chars().collect();
    let Some(start) = chars.iter().position(|c| !c.is_ascii()) else {
        return Ok(());
    };
    let end = start + chars[start..].iter().take_while(|c| !c.is_ascii()).count();
    if end == start + 1 {
        let c = u32::from(chars[start]);
        let shown = if c < 0x100 {
            format!("\\x{c:02x}")
        } else if c < 0x10000 {
            format!("\\u{c:04x}")
        } else {
            format!("\\U{c:08x}")
        };
        return Err(format!(
            "'ascii' codec can't encode character '{shown}' in position {start}: ordinal not in range(128)"
        ));
    }
    Err(format!("'ascii' codec can't encode characters in position {start}-{}: ordinal not in range(128)", end - 1))
}

/// Base64, in the standard alphabet with its padding.
pub(super) fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[(n >> (18 - 6 * i) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Base64 in lines: 57 bytes to a line of 76, each line ending `\n`.
pub(super) fn base64_lines(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(fold::MAX_LINE / 4 * 3) {
        out.push_str(&base64(chunk));
        out.push('\n');
    }
    out
}

/// The text in quoted-printable: each line of it, `\n` after each, through `body_encode` at 78 columns.
pub(super) fn quoted_printable(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut body: Vec<u8> = Vec::with_capacity(bytes.len() + 1);
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'\r' => {
                body.push(b'\n');
                if bytes.get(at + 1) == Some(&b'\n') {
                    at += 1;
                }
            }
            b => body.push(b),
        }
        at += 1;
    }
    if !body.ends_with(b"\n") || bytes.is_empty() {
        body.push(b'\n');
    }
    body_encode(&body, fold::MAX_LINE)
}

/// Quoted-printable (RFC 2045) of text whose lines end `\n`, in lines of at most `maxlinelen`.
pub(super) fn body_encode(body: &[u8], maxlinelen: usize) -> String {
    let mut translated = String::with_capacity(body.len());
    for &b in body {
        if b == b'\n' || b == b'\r' || b == b'\t' || ((b' '..=b'~').contains(&b) && b != b'=') {
            translated.push(char::from(b));
        } else {
            translated.push_str(&format!("={b:02X}"));
        }
    }
    let quote = |c: u8| format!("={c:02X}");
    let mut encoded: Vec<String> = Vec::new();
    let maxlinelen1 = maxlinelen - 1;
    for line in translated.split_terminator('\n') {
        let line = line.as_bytes();
        let text = |from: usize, to: usize| String::from_utf8_lossy(&line[from..to.max(from)]).into_owned();
        let mut start = 0i64;
        let laststart = line.len() as i64 - 1 - maxlinelen as i64;
        while start <= laststart {
            let stop = (start as usize) + maxlinelen1;
            if line[stop - 2] == b'=' {
                encoded.push(text(start as usize, stop - 1));
                start = stop as i64 - 2;
            } else if line[stop - 1] == b'=' {
                encoded.push(text(start as usize, stop));
                start = stop as i64 - 1;
            } else {
                encoded.push(text(start as usize, stop) + "=");
                start = stop as i64;
            }
        }
        match line.last() {
            Some(&c) if c == b' ' || c == b'\t' => {
                let room = start - laststart;
                let q = if room >= 3 {
                    quote(c)
                } else if room == 2 {
                    format!("{}=\n", char::from(c))
                } else {
                    format!("=\n{}", quote(c))
                };
                encoded.push(text(start as usize, line.len() - 1) + &q);
            }
            _ => encoded.push(text(start as usize, line.len())),
        }
    }
    if translated.ends_with('\n') {
        encoded.push(String::new());
    }
    encoded.join("\n")
}

/// The text's lines, each ended CRLF, the last as it is.
fn write_lines(text: &[u8], out: &mut Vec<u8>) {
    let mut at = 0;
    let mut line_start = 0;
    while at < text.len() {
        match text[at] {
            b'\r' | b'\n' => {
                out.extend_from_slice(&text[line_start..at]);
                out.extend_from_slice(fold::LINESEP.as_bytes());
                if text[at] == b'\r' && text.get(at + 1) == Some(&b'\n') {
                    at += 1;
                }
                at += 1;
                line_start = at;
            }
            _ => at += 1,
        }
    }
    out.extend_from_slice(&text[line_start..]);
}

/// A boundary no line of `text` is: fifteen `=`, a 19-digit number drawn below 2^63 - 1, `==`, and `.0`, `.1`, ...
/// after it while a line of the text is that boundary.
fn make_boundary(text: &[u8], draws: &dyn Draws) -> String {
    let token = loop {
        let drawn = draws.number() >> 1;
        if drawn < i64::MAX as u64 {
            break drawn;
        }
    };
    let boundary = format!("==============={token:019}==");
    let mut candidate = boundary.clone();
    let mut counter = 0u64;
    loop {
        let pattern = format!("(?m)^--{}(--)?$", regex::escape(&candidate));
        let taken = regex::bytes::Regex::new(&pattern).is_ok_and(|re| re.is_match(text));
        if !taken {
            return candidate;
        }
        candidate = format!("{boundary}.{counter}");
        counter += 1;
    }
}

/// The part's bytes: its body first, which draws the boundaries of the multiparts
/// inside it before its own, then its headers above it.
pub(super) fn write(part: &Part, draws: &dyn Draws) -> Result<Vec<u8>, String> {
    let mut body: Vec<u8> = Vec::new();
    let mut boundary = None;
    match &part.body {
        Body::Lines(text) => write_lines(text.as_bytes(), &mut body),
        Body::Raw(text) => body.extend_from_slice(text.as_bytes()),
        Body::Message(bytes) => body.extend_from_slice(&super::rfc822::rewrite(bytes)?),
        Body::Unwritable => return Err("'str' object has no attribute 'policy'".to_owned()),
        Body::Parts(parts) => {
            let texts = parts.iter().map(|p| write(p, draws)).collect::<Result<Vec<_>, _>>()?;
            let chosen = make_boundary(&texts.join(fold::LINESEP.as_bytes()), draws);
            body.extend_from_slice(format!("--{chosen}{}", fold::LINESEP).as_bytes());
            for (i, text) in texts.iter().enumerate() {
                if i > 0 {
                    body.extend_from_slice(format!("{}--{chosen}{}", fold::LINESEP, fold::LINESEP).as_bytes());
                }
                body.extend_from_slice(text);
            }
            body.extend_from_slice(format!("{}--{chosen}--{}", fold::LINESEP, fold::LINESEP).as_bytes());
            boundary = Some(chosen);
        }
    }
    let mut out: Vec<u8> = Vec::new();
    for (name, value) in &part.headers {
        let value = match (value, &boundary) {
            (Value::ContentType { main, sub, params }, Some(chosen)) => {
                let mut params = params.clone();
                params.push(("boundary".to_owned(), chosen.clone()));
                Value::ContentType { main: main.clone(), sub: sub.clone(), params }
            }
            _ => value.clone(),
        };
        out.extend_from_slice(header(name, &value)?.as_bytes());
    }
    out.extend_from_slice(fold::LINESEP.as_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}
