//! A GET's query string as the routes read it: its Latin-1 text parted at `&` into `name=value` pairs, `+` a space
//! and `%XX` escapes decoded, each name's first value, and a blank value no value at all; and a number in it
//! (`mm_kernel::parsed::text_as_int`).

use mm_kernel::errors::Problem;
use mm_kernel::parsed::text_as_int;

use crate::asked::{self, Here, Part};

/// The query string's names and their first values, in the order the names first came, and the request it came with,
/// whose route each name read is asked of (`asked`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query(Vec<(String, String)>, Here);

impl Query {
    /// The pairs of `query`, read as Latin-1 and parted at `&`: one with no `=` or no value is left out, `+` is a
    /// space and `%XX` escapes are decoded, and each name keeps its first value.
    pub fn parse(query: &[u8]) -> Query {
        let text: String = query.iter().map(|&b| char::from(b)).collect();
        let mut first: Vec<(String, String)> = Vec::new();
        for pair in text.split('&').filter(|p| !p.is_empty()) {
            let Some((name, value)) = pair.split_once('=') else { continue };
            if value.is_empty() {
                continue;
            }
            let name = unquote(&name.replace('+', " "));
            if first.iter().all(|(seen, _)| *seen != name) {
                first.push((name, unquote(&value.replace('+', " "))));
            }
        }
        Query(first, asked::here())
    }

    /// The value given for `name`, None when none was or it was blank.
    pub fn text(&self, name: &str) -> Option<&str> {
        self.1.ask(Part::Query, name);
        self.0.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    /// A number given for `name` (the schemas' `Number`), `default` when none was: anything that isn't one is the
    /// `bad request` refusal.
    pub fn number(&self, name: &str, default: i64) -> Result<i64, Problem> {
        match self.text(name) {
            None => Ok(default),
            Some(given) => text_as_int(given).ok_or_else(Problem::bad_request),
        }
    }
}

/// Text read as Latin-1 with its percent escapes decoded: each run of ASCII has its `%XX` escapes made bytes and
/// read as UTF-8, a byte that isn't UTF-8 read as U+FFFD; every other character stays as it is.
fn unquote(text: &str) -> String {
    if !text.contains('%') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut ascii: Vec<u8> = Vec::new();
    for c in text.chars() {
        if c.is_ascii() {
            ascii.push(c as u8);
        } else {
            out.push_str(&unquote_ascii(&ascii));
            ascii.clear();
            out.push(c);
        }
    }
    out.push_str(&unquote_ascii(&ascii));
    out
}

fn unquote_ascii(run: &[u8]) -> String {
    let mut bytes = Vec::with_capacity(run.len());
    let mut i = 0;
    while i < run.len() {
        let escaped = (run[i] == b'%')
            .then(|| run.get(i + 1..i + 3))
            .flatten()
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok().filter(|_| hex.bytes().all(|b| b.is_ascii_hexdigit())));
        match escaped {
            Some(byte) => {
                bytes.push(byte);
                i += 3;
            }
            None => {
                bytes.push(run[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}
