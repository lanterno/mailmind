//! The search grammar, parsed.
//!
//! ```text
//! from:VALUE subject:VALUE body:VALUE to:VALUE cc:VALUE  -> words to find, in that field
//! "a phrase"  bareword                            -> words to find anywhere
//! is:unread|read|flagged|answered|junk            -> a flag
//! is:starred                                     -> flagged, as the app calls it
//! is:newsletter|receipt|notification              -> a bucket, by its shorthand
//! is:snoozed                                      -> snoozed mail, which is otherwise out of sight
//! bucket:VALUE  category:VALUE                    -> exact
//! has:attachment                                  -> has one
//! in:FOLDER  account:EMAIL                        -> exact
//! label:NAME                                      -> a Gmail label the message carries, in any case
//! before:YYYY-MM-DD  after:YYYY-MM-DD             -> a day, from the person's own midnight
//! -TOKEN                                          -> negation
//! ```
//!
//! The parser is total: no text fails to parse, and text past [`MAX_CHARS`] is cut. A [`QuerySpec`] is what search,
//! saved views and a bulk command's plan all read a query as. Space is Unicode's White_Space and a word is lowercased
//! by Rust's own full mapping (`str::to_lowercase`), and a date is only ever a day, YYYY-MM-DD, as the page, the Mac
//! app and the AI write one.

use crate::words;
pub use mm_kernel::isoformat::Wall;

/// The most characters of a query the parser reads, after the space around it.
pub const MAX_CHARS: usize = 512;

/// The fields `FIELD:words` searches in.
pub const FIELDS: [&str; 5] = ["from", "subject", "body", "to", "cc"];
/// The flags `is:` asks about.
pub const FLAGS: [&str; 5] = ["unread", "read", "flagged", "answered", "junk"];
/// The other words `is:` takes for a flag, and the flag each means: the app calls a flagged message starred.
pub const FLAG_ALIAS: [(&str, &str); 1] = [("starred", "flagged")];
/// The shorthand `is:` and `bucket:` take for a bucket, and the classifier's name for it.
pub const BUCKET_ALIAS: [(&str, &str); 15] = [
    ("newsletter", "newsletters/marketing"),
    ("newsletters", "newsletters/marketing"),
    ("marketing", "newsletters/marketing"),
    ("receipt", "receipts/transactional"),
    ("receipts", "receipts/transactional"),
    ("transactional", "receipts/transactional"),
    ("notification", "automated-notifications"),
    ("notifications", "automated-notifications"),
    ("automated", "automated-notifications"),
    ("spam", "spam/scam"),
    ("scam", "spam/scam"),
    ("blocked", "blocked"),
    ("personal", "personal/protected"),
    ("protected", "personal/protected"),
    ("other", "other/personal-ish"),
];
/// What the search box offers as you type, in the order it offers them: the operators this parser reads.
pub const OPERATORS: [&str; 14] = [
    "from", "to", "cc", "subject", "body", "is", "has", "in", "label", "account", "before", "after", "bucket",
    "category",
];
/// The `is:` values worth a line of their own. Most buckets have several words, and one of each is enough to offer.
/// A flag is offered by the word the app calls it: starred, not flagged.
pub const IS_OFFERED: [&str; 9] =
    ["unread", "read", "starred", "answered", "junk", "snoozed", "newsletter", "receipt", "notification"];
/// The `has:` values worth offering.
pub const HAS_OFFERED: [&str; 1] = ["attachment"];
/// `is:` values that pick out part of the mailbox: a content lane or a minority flag. Not "read", which is usually
/// most mail, though its inverse "unread" is.
const NARROW_IS: [&str; 15] = [
    "newsletter",
    "newsletters",
    "marketing",
    "receipt",
    "receipts",
    "transactional",
    "notification",
    "notifications",
    "automated",
    "spam",
    "scam",
    "flagged",
    "starred",
    "unread",
    "junk",
];

/// What a clause asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Words to find anywhere.
    Text,
    /// Words to find in one field, which [`Clause::field`] names.
    Field,
    /// A flag, which [`Clause::field`] names.
    Flag,
    Snoozed,
    /// A bucket, by the classifier's name for it.
    Bucket,
    /// The AI's category.
    Category,
    Attachment,
    /// A folder, by its name.
    Folder,
    /// A Gmail label, by its name.
    Label,
    /// An account, by its address.
    Account,
    /// Before a time, in seconds since the epoch.
    Before,
    /// At or after a time, in seconds since the epoch.
    After,
}

impl Kind {
    /// Its name, in lowercase.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Text => "text",
            Kind::Field => "field",
            Kind::Flag => "flag",
            Kind::Snoozed => "snoozed",
            Kind::Bucket => "bucket",
            Kind::Category => "category",
            Kind::Attachment => "attachment",
            Kind::Folder => "folder",
            Kind::Label => "label",
            Kind::Account => "account",
            Kind::Before => "before",
            Kind::After => "after",
        }
    }
}

/// What a clause holds besides its kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Text(String),
    Seconds(i64),
}

/// One thing a query asks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clause {
    pub kind: Kind,
    pub value: Option<Value>,
    /// The field a [`Kind::Field`] searches, or the flag a [`Kind::Flag`] asks about.
    pub field: Option<&'static str>,
    pub negated: bool,
    /// Asked for, it picks out part of the mailbox.
    pub narrows: bool,
}

impl Clause {
    fn new(kind: Kind, value: Option<Value>, negated: bool, narrows: bool) -> Clause {
        Clause { kind, value, field: None, negated, narrows }
    }

    fn text(kind: Kind, value: &str, negated: bool, narrows: bool) -> Clause {
        Clause::new(kind, Some(Value::Text(value.to_owned())), negated, narrows)
    }
}

/// A query, read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QuerySpec {
    pub clauses: Vec<Clause>,
}

impl QuerySpec {
    /// Reads `text`. A date is a day in the person's own zone, which `zone` places: it gives the seconds since the
    /// epoch at a wall-clock time, or None where it can't, and the clause is then left out.
    pub fn parse(text: &str, zone: impl Fn(Wall) -> Option<i64>) -> QuerySpec {
        QuerySpec::parse_with(text, |written| day(written, &zone))
    }

    /// Reads `text`, with `dates` reading what follows `before:` and `after:` into seconds since the epoch, or None
    /// where it reads as no time, which leaves the clause out: it says nothing, and is no word to search for either.
    pub fn parse_with(text: &str, dates: impl Fn(&str) -> Option<i64>) -> QuerySpec {
        let text = text.trim();
        let text = text.char_indices().nth(MAX_CHARS).map_or(text, |(end, _)| &text[..end]);
        // A quote left open, or a backslash at the end, and the words can't be told by the quoting: they are then
        // what's between the spaces.
        let tokens = words::split(text).unwrap_or_else(|| text.split_whitespace().map(str::to_owned).collect());
        QuerySpec { clauses: tokens.iter().filter_map(|token| clause(token, &dates)).collect() }
    }

    /// Whether it picks out part of the mailbox, which a bulk command must. A folder or an account alone spans
    /// nearly everything, and a negation never narrows on its own.
    pub fn narrows(&self) -> bool {
        self.clauses.iter().any(|c| c.narrows && !c.negated)
    }

    pub fn names_folder(&self) -> bool {
        self.clauses.iter().any(|c| c.kind == Kind::Folder && !c.negated)
    }

    /// Whether it finds snoozed mail, which a search leaves out but where it is asked for.
    pub fn finds_snoozed(&self) -> bool {
        self.clauses.iter().any(|c| c.kind == Kind::Snoozed && !c.negated)
    }
}

fn clause(token: &str, dates: impl Fn(&str) -> Option<i64>) -> Option<Clause> {
    let negated = token.len() > 1 && token.starts_with('-');
    let token = if negated { &token[1..] } else { token };
    // An operator is what comes before the first colon, in any case.
    let (name, value) = token.split_once(':').unzip();
    let name = name.map(str::to_lowercase);
    let named = |operator: &str| name.as_deref() == Some(operator);
    let value = value.unwrap_or("");
    let lower = value.to_lowercase();
    let alias = BUCKET_ALIAS.iter().find(|(word, _)| *word == lower).map(|&(_, bucket)| bucket);
    let narrow_is = NARROW_IS.contains(&lower.as_str());
    let field = FIELDS.into_iter().find(|&f| named(f));

    if let Some(field) = field
        && !value.is_empty()
    {
        return Some(Clause { field: Some(field), ..Clause::text(Kind::Field, value, negated, true) });
    }
    if named("is") {
        let flag = FLAG_ALIAS.iter().find(|(word, _)| *word == lower).map_or(lower.as_str(), |&(_, flag)| flag);
        if let Some(flag) = FLAGS.into_iter().find(|f| *f == flag) {
            return Some(Clause { field: Some(flag), ..Clause::new(Kind::Flag, None, negated, narrow_is) });
        }
        if lower == "snoozed" {
            return Some(Clause::new(Kind::Snoozed, None, negated, false));
        }
        if let Some(bucket) = alias {
            return Some(Clause::text(Kind::Bucket, bucket, negated, narrow_is));
        }
    }
    if !value.is_empty() {
        if named("bucket") {
            return Some(Clause::text(Kind::Bucket, alias.unwrap_or(lower.as_str()), negated, true));
        }
        if named("category") {
            return Some(Clause::text(Kind::Category, &lower, negated, true));
        }
    }
    if named("has") && lower == "attachment" {
        return Some(Clause::new(Kind::Attachment, None, negated, true));
    }
    if !value.is_empty() {
        if named("in") {
            return Some(Clause::text(Kind::Folder, value, negated, false));
        }
        if named("label") {
            return Some(Clause::text(Kind::Label, value, negated, true));
        }
        if named("account") {
            return Some(Clause::text(Kind::Account, value, negated, false));
        }
        for (operator, kind) in [("before", Kind::Before), ("after", Kind::After)] {
            if named(operator) {
                return dates(value).map(|seconds| Clause::new(kind, Some(Value::Seconds(seconds)), negated, true));
            }
        }
    }
    (!token.trim().is_empty()).then(|| Clause::text(Kind::Text, token, negated, true))
}

/// `written` as a day, YYYY-MM-DD, from its first second in the person's own zone, which `zone` places; None for any
/// other text, a day the calendar doesn't have among them.
pub fn day(written: &str, zone: impl Fn(Wall) -> Option<i64>) -> Option<i64> {
    let bytes = written.as_bytes();
    let digits = |range: std::ops::Range<usize>| -> Option<u32> {
        bytes[range].iter().try_fold(0, |n, &b| b.is_ascii_digit().then(|| n * 10 + u32::from(b - b'0')))
    };
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let (year, month, day) = (digits(0..4)?, digits(5..7)?, digits(8..10)?);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    if year == 0 || !(1..=days).contains(&day) {
        return None;
    }
    zone(Wall { year: i32::try_from(year).ok()?, month, day, hour: 0, minute: 0, second: 0 })
}
