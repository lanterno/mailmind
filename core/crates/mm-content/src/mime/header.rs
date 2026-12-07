//! Header values as the reader shows them: address lists written out on one line, the address a reply goes to, the
//! date, a part's Content-ID and the type of its Content-Disposition.
//!
//! Of a header given twice, everything here reads the first.

use std::borrow::Cow;
use std::ops::Range;

use mail_parser::{Address, HeaderForm, HeaderName, Headers, Mailbox, ParsedValue};

use super::date;
use super::fields::header_text;

/// Characters that make a display name need quotes (RFC 5322 specials).
const SPECIALS: &[char] = &['(', ')', '<', '>', '@', ',', ':', ';', '.', '\\', '"', '[', ']'];

/// Text without the white space at its ends: Unicode's, and the four information separators `\x1c` to `\x1f` too.
pub(super) fn stripped(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
}

/// A raw header value as one line: what follows the colon, leading blanks and every line break gone, 8-bit bytes
/// read as a sync reads them (`header_text`): UTF-8, or windows-1252 where they aren't.
fn unfolded(raw: &[u8]) -> String {
    let text = header_text(raw);
    let text = text.trim_start_matches([' ', '\t']);
    text.chars().filter(|c| *c != '\r' && *c != '\n').collect()
}

/// An address header's list read again from `line`, the value as `unfolded` reads it, where its bytes aren't UTF-8,
/// so an 8-bit byte is the character a sync stores for it (`fields`), not the U+FFFD mail-parser reads, and a Reply-To
/// or a To says the address the sender's From does. None where mail-parser's own reading stands.
fn reread<'l>(raw: &[u8], line: &'l str) -> Option<ParsedValue<'l>> {
    std::str::from_utf8(raw).is_err().then(|| HeaderForm::Addresses.parse(line.as_bytes()))
}

/// A header value's text with its encoded words decoded, line breaks as spaces, white space off its ends.
fn decoded_text(raw: &[u8]) -> String {
    let line = unfolded(raw);
    let text = if line.contains("=?") {
        let parsed = HeaderForm::Text.parse(raw);
        parsed.value().as_text().map_or(line.clone(), str::to_owned)
    } else {
        line
    };
    stripped(&text.replace(['\r', '\n'], " ")).to_owned()
}

/// A parameter as written where mail-parser reads it otherwise, or None where its reading stands (RFC 2231 among it):
/// one written as RFC 2047 encoded words, decoded, the blanks between two encoded words going, as RFC 2047 says; or a
/// value not in quotes that holds a quote or a backslash outside its comments, as written to its end, as every other
/// value not in quotes reads (`name=="a.pdf"` names the file `="a.pdf"`, `name=\a.pdf` the file `\a.pdf`). mail-parser
/// takes the backslash for an escape and drops the closing quote.
pub(super) fn written_param(raw: Option<&[u8]>, name: &str) -> Option<String> {
    let written = param(&unfolded(raw?), name)?;
    if written.contains("=?") {
        let parsed = HeaderForm::Text.parse(written.as_bytes());
        return Some(parsed.value().as_text().map_or(written.as_str(), |text| text).trim().to_owned());
    }
    let bare = uncommented(&written);
    let bare = stripped(&bare);
    (!written.starts_with('"') && bare.contains(['"', '\\'])).then(|| bare.to_owned())
}

/// A parameter's value as a header line writes it, `name=token` or `name="quoted string"`, quotes undone, the line
/// split at each `;` neither quoted nor in a comment ([`lexed`]).
fn param(line: &str, name: &str) -> Option<String> {
    let segments: Vec<&str> = params(line.as_bytes()).filter_map(|range| line.get(range)).collect();
    segments.into_iter().find_map(|segment| {
        let (key, value) = segment.split_once('=')?;
        if !key.trim().eq_ignore_ascii_case(name) {
            return None;
        }
        let value = value.trim();
        let Some(inner) = value.strip_prefix('"') else { return Some(value.to_owned()) };
        let mut text = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            match c {
                '"' => break,
                '\\' => text.extend(chars.next()),
                c => text.push(c),
            }
        }
        Some(text)
    })
}

/// Where a parameter whose value is empty lies in a raw header value: `name=""`, at its closing quote
/// ([`EmptyParam::Quoted`]), `name="` with only blanks after its quote to the end of the parameter, just after the
/// quote ([`EmptyParam::Unclosed`]), a bare `name` with no `=` at all, just after the name ([`EmptyParam::Bare`]), or
/// `name=` and blanks alone that mail-parser keeps, as `name=\x0b`, just after the `=` ([`EmptyParam::Blanks`]): the
/// value strips to nothing, as `name=" "` does, where mail-parser reads the blanks for it. That is also what
/// [`cut_short`] leaves of a value a vertical tab and a quote start. A bare `name=` has no value, nor has one of spaces
/// and tabs alone, so that is none of them, and an unclosed quote with more after it has that for its value.
pub(super) fn empty_param(raw: &[u8], name: &str) -> Option<EmptyParam> {
    params(raw).find_map(|segment| {
        let text = raw.get(segment.clone())?;
        let Some(equals) = text.iter().position(|&byte| byte == b'=') else {
            if !text.trim_ascii().eq_ignore_ascii_case(name.as_bytes()) {
                return None;
            }
            return Some(EmptyParam::Bare(segment.start + text.trim_ascii_end().len()));
        };
        let (key, value) = (text.get(..equals)?, text.get(equals + 1..)?);
        if !key.trim_ascii().eq_ignore_ascii_case(name.as_bytes()) {
            return None;
        }
        let blanks = value.len() - value.trim_ascii_start().len();
        let after_quote = segment.start + equals + 1 + blanks + 1;
        match value.trim_ascii() {
            b"\"\"" => Some(EmptyParam::Quoted(after_quote)),
            b"\"" => Some(EmptyParam::Unclosed(after_quote)),
            _ if value.iter().all(|&byte| is_blank(byte)) && value.iter().any(|&byte| kept_by_mail_parser(byte)) => {
                Some(EmptyParam::Blanks(segment.start + equals + 1))
            }
            _ => None,
        }
    })
}

/// The bytes of a raw Content-Type or Content-Disposition value to replace, and what with, for mail-parser to read its
/// parameters by the rules here. A parameter list is read as RFC 822 lexes it: a quote opens a quoted string wherever
/// it stands. So a parameter whose name is none ([`names_nothing`]) is dropped, and so is everything after a value
/// that a stray quote swallowed ([`swallowed`]): either becomes spaces. A vertical tab, a form feed or one of the
/// separators `\x1c` to `\x1f` is white space ([`is_blank`]), and mail-parser keeps them: one at either edge of a
/// parameter's name, or at either edge of a boundary, which is stripped at both, becomes a space, so `boundary=\x0bb1`
/// is `b1`, as Python's `email` reads it; but where `written_blanks` says the body's own delimiter lines write such
/// blanks after their `--` (`--\x0bb1`), those at a boundary's start stay. The strip on the right takes blanks inside a boundary's quotes too, where
/// mail-parser keeps them: the closing quote moves back over them. A blank at the start of any other value, at its end
/// or inside a value stays, but for a value of such blanks alone that a quote or a special cuts short ([`cut_short`]).
pub(super) fn param_replacements(raw: &[u8], written_blanks: bool) -> Vec<(usize, u8)> {
    let mut replaced = Vec::new();
    for param in params(raw) {
        let Some(text) = raw.get(param.clone()) else { continue };
        let equals = text.iter().position(|&byte| byte == b'=').map_or(param.end, |equals| param.start + equals);
        let name = raw.get(param.start..equals).unwrap_or_default();
        if names_nothing(name) {
            replaced.extend(blanked(raw, param));
            continue;
        }
        let end = swallowed(raw, equals + 1..param.end).unwrap_or(param.end);
        replaced.extend(blanked(raw, end..param.end));
        let lead = name.iter().take_while(|&&byte| is_blank(byte)).count();
        let trail = name.iter().rev().take_while(|&&byte| is_blank(byte)).count().min(name.len() - lead);
        let mut edges: Vec<usize> = (param.start..param.start + lead).chain(equals - trail..equals).collect();
        let bare_name = name.get(lead..name.len() - trail).unwrap_or_default();
        let value = raw.get(equals + 1..end).unwrap_or_default();
        let blanks = value.iter().rev().take_while(|&&byte| is_blank(byte)).count();
        let cut = cut_short(raw, equals + 1..end);
        if !cut.is_empty() {
            replaced.extend(cut);
        } else if bare_name.eq_ignore_ascii_case(b"boundary") && blanks < value.len() {
            let lead = if written_blanks { 0 } else { value.iter().take_while(|&&byte| is_blank(byte)).count() };
            edges.extend((equals + 1..equals + 1 + lead).chain(end - blanks..end));
            replaced.extend(closing_quote_moved(raw, equals + 1..end));
        }
        let spaces = edges.into_iter().filter(|&at| raw.get(at).copied().is_some_and(kept_by_mail_parser));
        replaced.extend(spaces.map(|at| (at, b' ')));
    }
    replaced
}

/// Whether a parameter's name, what comes before its `=`, is no parameter's name, so the parameter is dropped. Read
/// as RFC 822 lexes it, a name is a token, then RFC 2231's `*`, section and `*` if it has them: one a quote is in
/// (`c"harset`, `" name`, `name"`), one a `*` starts (`*name`) and one with a special or a byte no token holds is none
/// of them. mail-parser reads past such bytes, `name"=a.pdf` naming the file `a.pdf`, where a mail client names none and
/// the part is the body its type makes it. A name with a comment in it is left to mail-parser, which reads past the
/// comment as RFC 822 does, and so is one of blanks alone. A name blanks start that mail-parser keeps, then a space or
/// a tab, is none ([`unread_name`]).
fn names_nothing(name: &[u8]) -> bool {
    if unread_name(name) {
        return true;
    }
    let lead = name.iter().take_while(|&&byte| is_blank(byte)).count();
    let trail = name.iter().rev().take_while(|&&byte| is_blank(byte)).count();
    let bare = name.get(lead..name.len().saturating_sub(trail)).unwrap_or_default();
    if bare.is_empty() || bare.contains(&b'(') {
        return false;
    }
    let star = bare.iter().position(|&byte| byte == b'*').unwrap_or(bare.len());
    let (token, extension) = bare.split_at(star);
    let section = extension.get(1..).unwrap_or_default();
    let digits = section.iter().take_while(|byte| byte.is_ascii_digit()).count();
    let extension_ok = extension.is_empty() || matches!(section.get(digits..), Some(b"" | b"*"));
    token.is_empty() || !token.iter().all(|&byte| is_token_byte(byte)) || !extension_ok
}

/// Whether a byte may be in an RFC 2045 token: a printable ASCII byte that is no tspecial. A `*` is one too, but
/// [`names_nothing`] reads it as RFC 2231's.
fn is_token_byte(byte: u8) -> bool {
    (b'!'..=b'~').contains(&byte) && !b"()<>@,;:\\\"/[]?=*".contains(&byte)
}

/// Where a value ends when a stray quote after its start swallowed the `;` that ends it, and the parameters after it,
/// as RFC 822 lexes them ([`lexed`]): just after the closing quote of a value in quotes, or, for a value that isn't,
/// at the first `;` its stray quote swallowed, so the value reads as written to its `;`, quote and all. What follows
/// is junk in quotes, and `charset=""gbk"; name=a.pdf` names no file, as a mail client reads it, while
/// `filename=12"ruler.pdf; size=1` names the file `12"ruler.pdf` whether or not a parameter follows. A quote in a
/// comment is text, and swallows nothing. mail-parser opens a quoted string only at a value's start and reads on to
/// the next `;`, which names the part `a.pdf`, and `12` the other. None when no `;` is swallowed.
fn swallowed(raw: &[u8], value: Range<usize>) -> Option<usize> {
    let bytes = raw.get(value.clone())?;
    if !bytes.contains(&b';') {
        return None;
    }
    let lexed = lexed(bytes);
    let lead = bytes.iter().take_while(|&&byte| is_blank(byte)).count();
    let end = if bytes.get(lead) == Some(&b'"') {
        let mut escaped = false;
        let close = bytes.iter().enumerate().skip(lead + 1).position(|(_, &byte)| {
            let closes = !escaped && byte == b'"';
            escaped = !escaped && byte == b'\\';
            closes
        })?;
        lead + 1 + close + 1
    } else {
        let quote = bytes.iter().zip(&lexed).position(|(&byte, &lexed)| byte == b'"' && lexed == Lexed::Quoted)?;
        quote
            + bytes
                .get(quote..)?
                .iter()
                .zip(&lexed[quote..])
                .position(|(&byte, &lexed)| byte == b';' && lexed == Lexed::Quoted)?
    };
    let mut rest = bytes.get(end..)?.iter().zip(lexed.get(end..)?);
    rest.any(|(&byte, &lexed)| byte == b';' && lexed != Lexed::Comment).then_some(value.start + end)
}

/// Replacements that make spaces of the bytes in `range` but its line breaks, which keep a header's folds.
fn blanked(raw: &[u8], range: Range<usize>) -> impl Iterator<Item = (usize, u8)> {
    range.filter(|&at| raw.get(at).is_some_and(|&byte| !matches!(byte, b' ' | b'\r' | b'\n'))).map(|at| (at, b' '))
}

/// Whether a name names no parameter: one that starts with blanks mail-parser keeps, no space or tab before them,
/// then a space or a tab, folded or not, and the rest of the name, as `;\x0b name=`. The name's token is those blanks
/// alone, and no `=` comes after it, so the parameter is dropped. After a space or a tab, `; \x0bname=`, they are white
/// space with it, and the name is read.
fn unread_name(name: &[u8]) -> bool {
    let blanks = name.iter().take_while(|&&byte| kept_by_mail_parser(byte)).count();
    let rest = name.get(blanks..).unwrap_or_default();
    let unfolded = rest.strip_prefix(b"\r").unwrap_or(rest);
    let unfolded = unfolded.strip_prefix(b"\n").unwrap_or(unfolded);
    blanks > 0
        && unfolded.first().is_some_and(|&byte| byte == b' ' || byte == b'\t')
        && rest.iter().any(|&byte| !is_blank(byte))
}

/// A value that starts with blanks that are white space and that mail-parser keeps, right after its `=`, then a byte
/// that ends the value's token and not mail-parser's ([`ends_a_token`]), as `name=\x0b"a.pdf"`: as replacements that
/// make spaces of what follows those blanks to the parameter's end. The token ends at that byte, so the value is the
/// blanks alone, which strip to no name at all, and what comes after is dropped. mail-parser reads on through the
/// quote and names the part `"a.pdf`, a file, where the part is the body its type makes it. A line break is left as
/// it is. Empty when the value doesn't start so.
fn cut_short(raw: &[u8], value: Range<usize>) -> Vec<(usize, u8)> {
    let bytes = raw.get(value.clone()).unwrap_or_default();
    let blanks = bytes.iter().take_while(|&&byte| kept_by_mail_parser(byte)).count();
    if blanks == 0 || !bytes.get(blanks).is_some_and(|&byte| ends_a_token(byte)) {
        return Vec::new();
    }
    blanked(raw, value.start + blanks..value.end).collect()
}

/// Whether a byte ends the token that is a parameter's value where mail-parser reads on: a quote, a space, a tab, one
/// of RFC 2045's other tspecials or a `*`. A `;` ends the parameter for both and a `(` opens a comment for both, and a
/// `'` ends no token, being the end of an RFC 2231 charset.
fn ends_a_token(byte: u8) -> bool {
    matches!(
        byte,
        b'"' | b' ' | b'\t' | b')' | b'<' | b'>' | b'@' | b',' | b':' | b'\\' | b'/' | b'[' | b']' | b'?' | b'=' | b'*'
    )
}

/// A quoted value's blanks before its closing quote, as replacements that move the quote back over them, the bytes
/// after it to the old quote becoming spaces: `"b \x0b"` reads `"b"  `. None for a value not in quotes, with no such
/// blanks, or with a fold among them, whose leading blank the quote must not take.
fn closing_quote_moved(raw: &[u8], value: Range<usize>) -> Vec<(usize, u8)> {
    let bytes = raw.get(value.clone()).unwrap_or_default();
    let (Some(open), Some(close)) =
        (bytes.iter().position(|&byte| !is_blank(byte)), bytes.iter().rposition(|&byte| !is_blank(byte)))
    else {
        return Vec::new();
    };
    if open >= close || bytes.get(open) != Some(&b'"') || bytes.get(close) != Some(&b'"') {
        return Vec::new();
    }
    let inside = bytes.get(open + 1..close).unwrap_or_default();
    let blanks = inside.iter().rev().take_while(|&&byte| is_blank(byte)).count();
    let trailing = inside.get(inside.len() - blanks..).unwrap_or_default();
    if blanks == 0 || trailing.iter().any(|&byte| matches!(byte, b'\r' | b'\n')) {
        return Vec::new();
    }
    let quote = value.start + close - blanks;
    std::iter::once((quote, b'"')).chain((quote + 1..=value.start + close).map(|at| (at, b' '))).collect()
}

/// Where a `%` that starts no escape lies in the RFC 2231 values of a raw Content-Type or Content-Disposition value,
/// those of a parameter whose name ends in `*`: one not followed by two hex digits, after the charset and language a
/// value's first two `'` close, or anywhere in a value with no `'`. Such a `%` stays as written, so `name*=utf-8''%`
/// names a file `%`. mail-parser drops one cut off at a value's end, so the part would have no name and read as the
/// body its type makes it, and one before the end would leave the whole value undecoded. A value with one `'` is no
/// parameter, and to mail-parser no name: it is left as it is.
pub(super) fn bare_percents(raw: &[u8]) -> Vec<usize> {
    let mut found = Vec::new();
    for param in params(raw) {
        let Some(text) = raw.get(param.clone()) else { continue };
        let Some(equals) = text.iter().position(|&byte| byte == b'=') else { continue };
        let name = text.get(..equals).unwrap_or_default();
        let blanks = name.iter().rev().take_while(|&&byte| is_blank(byte)).count();
        if !name.get(..name.len() - blanks).is_some_and(|name| name.ends_with(b"*")) {
            continue;
        }
        let start = param.start + equals + 1;
        let value = raw.get(start..param.end).unwrap_or_default();
        let mut quotes = value.iter().enumerate().filter(|&(_, &byte)| byte == b'\'').map(|(at, _)| at);
        let from = match (quotes.next(), quotes.next()) {
            (None, _) => 0,
            (Some(_), None) => continue,
            (Some(_), Some(second)) => second + 1,
        };
        let escape = |at: usize| value.get(at..at + 2).is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit));
        found.extend(
            (from..value.len()).filter(|&at| value.get(at) == Some(&b'%') && !escape(at + 1)).map(|at| start + at),
        );
    }
    found
}

/// Whether a byte of a header is white space: an ASCII blank, a line end, a vertical tab, a form feed or a separator
/// from `\x1c` to `\x1f`.
fn is_blank(byte: u8) -> bool {
    byte.is_ascii_whitespace() || matches!(byte, 0x0b | 0x1c..=0x1f)
}

/// Whether mail-parser keeps a byte that is white space ([`is_blank`]) at a parameter's edge.
pub(super) fn kept_by_mail_parser(byte: u8) -> bool {
    matches!(byte, 0x0b | 0x0c | 0x1c..=0x1f)
}

/// How RFC 822 lexes a byte of a header value: in a quoted string (its quotes among it), in a comment (its parentheses
/// among them), or in neither.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lexed {
    Plain,
    Quoted,
    Comment,
}

/// Each byte of a header value as RFC 822 lexes it. A quote outside a comment opens a quoted string wherever it
/// stands, and a `(` outside a quoted string opens a comment, comments nesting; a backslash in either escapes the byte
/// after it, and a quote in a comment is text, opening nothing. A quoted string or a comment that never closes takes
/// the rest of the value.
fn lexed(raw: &[u8]) -> Vec<Lexed> {
    let (mut depth, mut quoted, mut escaped) = (0usize, false, false);
    raw.iter()
        .map(|&byte| {
            let lexed = if depth > 0 {
                Lexed::Comment
            } else if quoted {
                Lexed::Quoted
            } else {
                match byte {
                    b'"' => Lexed::Quoted,
                    b'(' => Lexed::Comment,
                    _ => Lexed::Plain,
                }
            };
            if escaped {
                escaped = false;
                return lexed;
            }
            match (lexed, byte) {
                (Lexed::Comment | Lexed::Quoted, b'\\') => escaped = true,
                (Lexed::Comment, b'(') => depth += 1,
                (Lexed::Comment, b')') => depth -= 1,
                (Lexed::Quoted, b'"') => quoted = !quoted,
                _ => {}
            }
            lexed
        })
        .collect()
}

/// Where each parameter of a raw header value lies, split at each `;` neither in a quoted string nor in a comment
/// ([`lexed`]), the value before the first left out.
fn params(raw: &[u8]) -> impl Iterator<Item = Range<usize>> {
    let mut start = 0;
    let mut segments = Vec::new();
    for (at, (&byte, lexed)) in raw.iter().zip(lexed(raw)).enumerate() {
        if byte == b';' && lexed == Lexed::Plain {
            segments.push(start..at);
            start = at + 1;
        }
    }
    segments.push(start..raw.len());
    segments.into_iter().skip(1)
}

/// How a parameter whose value is empty is written, and where: see [`empty_param`].
pub(super) enum EmptyParam {
    /// `name=""`: where its closing quote lies.
    Quoted(usize),
    /// `name="` with nothing after the quote: where the quote ends.
    Unclosed(usize),
    /// A bare `name`: where the name ends.
    Bare(usize),
    /// `name=` and blanks mail-parser keeps: where the `=` ends.
    Blanks(usize),
}

/// The first header with this name.
fn first<'m>(headers: &Headers<'m>, name: HeaderName<'static>) -> Option<mail_parser::Header<'m>> {
    headers.all(name).next()
}

/// What comes before a header value's first semicolon, lowercase, its comments left out: a Content-Disposition's type,
/// or a Content-Type as written. `inline (a picture)` is `inline`, and so is `inline(`, whose comment never closes and
/// takes the rest of the line, as mail-parser reads a Content-Type's.
pub(super) fn first_word(raw: &[u8]) -> String {
    let line = uncommented(&unfolded(raw));
    let kind = line.split(';').next().unwrap_or_default();
    stripped(kind).to_lowercase()
}

/// A header line without its RFC 822 comments: each from its `(` outside quotes to the `)` that closes it, comments
/// nesting and a backslash escaping the character after it, or to the end of the line when it never closes.
fn uncommented(line: &str) -> String {
    let (mut kept, mut depth, mut quoted, mut escaped) = (String::with_capacity(line.len()), 0usize, false, false);
    for c in line.chars() {
        if escaped {
            escaped = false;
        } else if depth > 0 {
            match c {
                '\\' => escaped = true,
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            continue;
        } else if quoted {
            escaped = c == '\\';
            quoted = c != '"';
        } else if c == '(' {
            depth = 1;
            continue;
        } else {
            quoted = c == '"';
        }
        if depth == 0 {
            kept.push(c);
        }
    }
    kept
}

/// The first Content-ID, without the angle brackets around it. None when there is no Content-ID.
pub(super) fn content_id(headers: &Headers<'_>) -> Option<String> {
    let found = headers.all(HeaderName::ContentId).next()?;
    Some(decoded_text(found.raw_value()).trim_matches(['<', '>']).to_owned())
}

/// The Date header, written the RFC 5322 way when it reads as a date, else as it came.
pub(super) fn date(headers: &Headers<'_>) -> String {
    let Some(found) = first(headers, HeaderName::Date) else { return String::new() };
    let line = unfolded(found.raw_value());
    match date::normalized(&line) {
        Some(written) => written,
        None => decoded_text(found.raw_value()),
    }
}

/// The address a reply goes to: the first address of Reply-To, bare, as the header wrote it, or empty. An address a
/// display name holds is a name.
pub(super) fn reply_to(headers: &Headers<'_>) -> String {
    headers
        .all(HeaderName::ReplyTo)
        .find_map(|found| {
            let written = unfolded(found.raw_value());
            let reread = reread(found.raw_value(), &written);
            let value = reread.as_ref().map_or_else(|| found.value(), ParsedValue::value);
            let read = value.as_address().and_then(|list| {
                // mail-parser joins what follows a broken `<...>` onto its address; an address the header doesn't
                // hold is no one's.
                list.mailboxes()
                    .filter_map(|mailbox| mailbox.address())
                    .find(|address| address.contains('@') && written.contains(*address))
                    .map(str::to_owned)
            });
            read.or_else(|| written_address(&written))
        })
        .map(|address| address.trim_matches(['.', '\'']).to_owned())
        .unwrap_or_default()
}

/// The first word of a header line that holds an `@`: an address found where the header's syntax broke.
fn written_address(line: &str) -> Option<String> {
    line.split(|c: char| c.is_whitespace() || "<>,;:()\"".contains(c))
        .find(|word| word.contains('@'))
        .map(str::to_owned)
}

/// An address list header written out on one line: `Name <local@domain>`, a name with specials in quotes, a group as
/// `Name: members;`. Empty when the message has no such header.
pub(super) fn addresses(headers: &Headers<'_>, name: HeaderName<'static>) -> String {
    let Some(found) = first(headers, name) else { return String::new() };
    let line = unfolded(found.raw_value());
    let reread = reread(found.raw_value(), &line);
    let value = reread.as_ref().map_or_else(|| found.value(), ParsedValue::value);
    let Some(list) = value.as_address().map(|list| list.iter().collect::<Vec<_>>()) else {
        return decoded_text(found.raw_value());
    };
    if list.is_empty() {
        return decoded_text(found.raw_value());
    }
    let written: Vec<String> = list
        .iter()
        .map(|address| match address {
            Address::Mailbox(mailbox) => mailbox_text(mailbox, &line),
            Address::Group(group) => {
                let members: Vec<String> = group.mailboxes().map(|mailbox| mailbox_text(&mailbox, &line)).collect();
                let name = group.name().unwrap_or_default();
                let members = if members.is_empty() { String::new() } else { format!(" {}", members.join(", ")) };
                format!("{}:{};", quoted(name), members)
            }
        })
        .collect();
    let text = written.join(", ");
    stripped(&text.replace(['\r', '\n'], " ")).to_owned()
}

/// A display name, in quotes when it holds a special, with its quotes and backslashes escaped.
fn quoted(name: &str) -> Cow<'_, str> {
    if name.contains(SPECIALS) { Cow::Owned(quoted_always(name)) } else { Cow::Borrowed(name) }
}

/// One mailbox written out: `Name <address>`, the bare address, or a name with no address alone. `line` is
/// the header as written, which says what mail-parser's reading can't: whether a name was quoted.
fn mailbox_text(mailbox: &Mailbox<'_>, line: &str) -> String {
    let name = mailbox.name().map(str::trim).filter(|name| !name.is_empty());
    let Some(address) = mailbox.address() else {
        // `Bo <>` names an empty address, which is kept; a lone word `bo` is a name and no address.
        let empty_named = |name: &str| {
            line.match_indices(name).any(|(at, _)| {
                let after = line.get(at + name.len()..).unwrap_or_default();
                after.trim_start_matches('"').trim_start().starts_with("<>")
            })
        };
        return match name {
            Some(name) if empty_named(name) => format!("{} <>", quoted(name)),
            Some(name) => name.to_owned(),
            None => "<>".to_owned(),
        };
    };
    // A source route (`<@relay:local@domain>`, obsolete since RFC 2822) isn't written, nor are blanks around the `@`.
    let mut address = address.trim();
    if address.starts_with('@')
        && let Some((_, rest)) = address.rsplit_once(':')
    {
        address = rest;
    }
    let address = bare(address);
    let Some(name) = name else {
        return if address.is_empty() { "<>".to_owned() } else { address };
    };
    // A quoted local part (`"quoted local"@example.test`) reads to mail-parser as a name with the domain alone.
    if address.starts_with('@') && line.contains(&format!("\"{name}\"@")) {
        return format!("{}{address}", quoted_always(name));
    }
    // The blanks between a name's words become one, unless the name was quoted.
    let name = if line.contains(name) && !line.contains(&format!("\"{name}\"")) {
        Cow::Owned(name.split_whitespace().collect::<Vec<_>>().join(" "))
    } else {
        Cow::Borrowed(name)
    };
    format!("{} <{address}>", quoted(&name))
}

/// An address written out: the domain without blanks, a local part with blanks inside it in quotes, one blank
/// between its words. `Bo Lin bo@example.test` is `"Bo Lin bo"@example.test`, not an address no one wrote.
fn bare(address: &str) -> String {
    let (local, domain) = match address.rsplit_once('@') {
        Some((local, domain)) => (local.trim(), Some(domain)),
        None => (address, None),
    };
    let local = if local.contains(char::is_whitespace) {
        quoted_always(&local.split_whitespace().collect::<Vec<_>>().join(" "))
    } else {
        local.to_owned()
    };
    match domain {
        Some(domain) => format!("{local}@{}", domain.chars().filter(|c| !c.is_whitespace()).collect::<String>()),
        None => local,
    }
}

/// Text in quotes, its quotes and backslashes escaped.
fn quoted_always(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}
