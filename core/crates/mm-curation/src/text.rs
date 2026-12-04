//! Text as the classifier reads it: what a word is, what whitespace is and what lower case makes of a sender or a
//! rule. The `regex` crate's tables answer what a character is; case is Rust's own (`str::to_lowercase`), the same
//! for a message and for the rules it is matched against, which are lowered as they are read.

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::Regex;

/// Where a word starts: at the start, or after a character that isn't a word's. A word's character is a letter, a
/// number or `_`; the `regex` crate's own `\w` and `\b` count marks and connector punctuation too. Case is never
/// ignored in it, which would add the marks that fold to a letter.
macro_rules! word_starts {
    () => {
        r"(?-i:\A|[^\p{L}\p{N}_])"
    };
}

/// Where a word ends: at the end, or before a character that isn't a word's.
macro_rules! word_ends {
    () => {
        r"(?-i:\z|[^\p{L}\p{N}_])"
    };
}

/// A word's character: a letter, a number or `_`.
macro_rules! word {
    () => {
        r"(?-i:[\p{L}\p{N}_])"
    };
}

/// Whitespace: Unicode's White_Space, and the four information separators U+001C to U+001F.
macro_rules! space {
    () => {
        r"(?-i:[\s\x1C-\x1F])"
    };
}

pub(crate) use {space, word, word_ends, word_starts};

/// A pattern written in this crate, which compiles.
pub(crate) fn pattern(source: &str) -> Regex {
    Regex::new(source).expect("a pattern written in this crate compiles")
}

/// Whether `c` is whitespace, which `strip` goes by: Unicode's White_Space, which Rust's `is_whitespace` is, and the
/// four information separators U+001C to U+001F.
pub(crate) fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// `s` without the whitespace around it.
pub(crate) fn strip(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// `s` in lower case: each character's full lowercase mapping, and a capital sigma that ends a word as a final
/// sigma, as Rust's `str::to_lowercase` makes them. Text with no capital in it is borrowed as it is.
pub(crate) fn lower(s: &str) -> Cow<'_, str> {
    if s.is_ascii() && !s.bytes().any(|b| b.is_ascii_uppercase()) {
        Cow::Borrowed(s)
    } else {
        Cow::Owned(s.to_lowercase())
    }
}

/// How many characters of `s` are digits: a decimal digit (Nd), or one Unicode gives a digit value without making it
/// decimal, as `²` and `①` are. The list is Unicode 16.0's Numeric_Type=Digit, which no `regex` class names.
pub(crate) fn digits(s: &str) -> usize {
    if s.is_ascii() { s.bytes().filter(u8::is_ascii_digit).count() } else { DIGIT.find_iter(s).count() }
}

static DIGIT: LazyLock<Regex> = LazyLock::new(|| {
    pattern(concat!(
        r"[\p{Nd}\x{B2}\x{B3}\x{B9}\x{1369}-\x{1371}\x{19DA}\x{2070}\x{2074}-\x{2079}\x{2080}-\x{2089}",
        r"\x{2460}-\x{2468}\x{2474}-\x{247C}\x{2488}-\x{2490}\x{24EA}\x{24F5}-\x{24FD}\x{24FF}",
        r"\x{2776}-\x{277E}\x{2780}-\x{2788}\x{278A}-\x{2792}\x{10A40}-\x{10A43}\x{10E60}-\x{10E68}",
        r"\x{11052}-\x{1105A}\x{1F100}-\x{1F10A}]",
    ))
});

/// `s` as a pattern that ignores case reads it. Such a pattern takes `İ` and `ı` for `i` too, as their simple case
/// mappings lead there, and the `regex` crate's case folding doesn't. So each is written `i`, which changes nothing
/// else a pattern here asks of it: all three are letters, one character each.
pub(crate) fn i_folded(s: &str) -> Cow<'_, str> {
    if s.contains(['\u{130}', '\u{131}']) {
        Cow::Owned(s.replace(['\u{130}', '\u{131}'], "i"))
    } else {
        Cow::Borrowed(s)
    }
}
