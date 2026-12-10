//! What a browser has open outside the element being dropped, as far as the sanitizer follows it: for where a form is
//! an empty element, and where a tag closes the element being dropped from outside it (`Sanitizer::open` and `end`).
//!
//! It follows a browser's tree builder by its plainer rules: what a start tag closes before it opens, the table's
//! parts a browser opens by itself and closes, and how far an end tag reaches. Where it errs it keeps an element open
//! that a browser has closed, so at worst a dropped element ends early at that element's end tag, and more of the
//! message shows than a browser shows; it never ends one later than the end tag that ends it by the count.
//!
//! A dropped `<svg>` or `<math>` keeps one of its own (`dropped::Foreign`): its elements, and the HTML a browser reads
//! in those of them that hold HTML, which the same rules move. An element of theirs matches no HTML tag, and one that
//! holds HTML stops a browser's scope and is special, as the spec lists it. There an error goes the other way: HTML
//! kept open that a browser has closed holds the root's end tag, so the root ends later than a browser ends it, and
//! less of the message shows.

use std::collections::HashMap;

use super::dropped::Element;

/// How many elements it keeps track of. Past that it opens no more, which only keeps it from ending a dropped
/// element at the end tag of one it didn't open.
const OPEN_LIMIT: usize = 256;

/// How many of `reaches`'s answers it keeps: more than the names it can have open, each of which an answer may take a
/// look through all that is open for.
const REACHED_LIMIT: usize = 1024;

/// The elements with no content, and those a browser ignores the start tag of in a body: they open nothing.
#[rustfmt::skip]
const OPENS_NOTHING: &[&str] = &[
    "area", "base", "basefont", "bgsound", "br", "col", "embed", "frame", "hr", "image", "img", "input", "keygen",
    "link", "meta", "param", "source", "track", "wbr", "html", "head", "body", "frameset",
];

/// The parts of a table, of which the one open last decides how a browser reads what follows, a `<template>` being
/// a new start.
const TABLE_PARTS: &[&str] = &["table", "tbody", "thead", "tfoot", "tr", "td", "th", "caption", "template"];

/// The table's parts in which a browser reads a `<form>` as an empty element: outside a cell or a caption.
const NOT_IN_A_CELL: &[&str] = &["table", "tbody", "thead", "tfoot", "tr"];

/// The elements a browser's scope stops at, and those of its table scope.
const SCOPE: &[&str] = &["applet", "caption", "html", "table", "td", "th", "marquee", "object", "template"];
const TABLE_SCOPE: &[&str] = &["html", "table", "template"];

/// The elements that mark where a browser's list of formatting elements to open again starts.
const MARKERS: &[&str] = &["applet", "caption", "marquee", "object", "td", "th", "template"];

/// Start tags that close a `<p>` open in reach before a browser opens them.
#[rustfmt::skip]
const CLOSES_P: &[&str] = &[
    "address", "article", "aside", "blockquote", "center", "details", "dialog", "dir", "div", "dl", "fieldset",
    "figcaption", "figure", "footer", "header", "hgroup", "main", "menu", "nav", "ol", "p", "search", "section",
    "summary", "ul", "h1", "h2", "h3", "h4", "h5", "h6", "pre", "listing", "plaintext", "xmp", "li", "dd", "dt",
    "table", "form",
];

/// The headings, any of which ends any other.
const HEADINGS: &[&str] = &["h1", "h2", "h3", "h4", "h5", "h6"];

/// The formatting elements, whose end tag a browser reads by an algorithm of its own.
const FORMATTING: &[&str] =
    &["a", "b", "big", "code", "em", "font", "i", "nobr", "s", "small", "strike", "strong", "tt", "u"];

/// The HTML elements of a browser's special category: an end tag but theirs, a formatting element's, and those a
/// scope decides, doesn't reach past one.
#[rustfmt::skip]
const SPECIAL: &[&str] = &[
    "address", "applet", "area", "article", "aside", "base", "basefont", "bgsound", "blockquote", "body", "br",
    "button", "caption", "center", "col", "colgroup", "dd", "details", "dialog", "dir", "div", "dl", "dt", "embed",
    "fieldset", "figcaption", "figure", "footer", "form", "frame", "frameset", "h1", "h2", "h3", "h4", "h5", "h6",
    "head", "header", "hgroup", "hr", "html", "iframe", "img", "input", "keygen", "li", "link", "listing", "main",
    "marquee", "menu", "meta", "nav", "noembed", "noframes", "noscript", "object", "ol", "p", "param", "plaintext",
    "pre", "script", "search", "section", "select", "source", "style", "summary", "table", "tbody", "td",
    "template", "textarea", "tfoot", "th", "thead", "title", "tr", "track", "ul", "wbr", "xmp",
];

/// The end tags a body closes an element at by its scope, past what is open after it, special or not: of a special
/// element with a rule of its own, of an applet, a marquee or an object, and of a select, as a browser that reads what
/// a select holds as a body does (the customizable select's parser), and one that reads it in a mode of its own, where
/// nothing special opens in it, both close one. Any other special element's a body reads
/// as any other end tag, from what is open last back to the first special element.
#[rustfmt::skip]
const BY_SCOPE: &[&str] = &[
    "address", "applet", "article", "aside", "blockquote", "button", "center", "dd", "details", "dialog", "dir", "div",
    "dl", "dt", "fieldset", "figcaption", "figure", "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "header",
    "hgroup", "li", "listing", "main", "marquee", "menu", "nav", "object", "ol", "p", "pre", "search", "section",
    "select", "summary", "ul",
];

/// The start tags of a table's parts that close the cell, row or section open, and with it all open in that.
pub(super) const TABLE_STARTS: &[&str] = &["caption", "col", "colgroup", "tbody", "td", "tfoot", "th", "thead", "tr"];

/// The end tags of a table's parts.
pub(super) const TABLE_ENDS: &[&str] = &["caption", "table", "tbody", "td", "tfoot", "th", "thead", "tr"];

/// An element open: an HTML element, by its name, or an `<svg>`'s or `<math>`'s.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Open {
    Html(String),
    Foreign(Element),
}

impl Open {
    /// The HTML element's name, or None for an `<svg>`'s or `<math>`'s.
    pub(super) fn html(&self) -> Option<&str> {
        match self {
            Self::Html(name) => Some(name),
            Self::Foreign(_) => None,
        }
    }

    /// Whether it is the HTML element `name`.
    fn is(&self, name: &str) -> bool {
        self.html() == Some(name)
    }

    /// Whether it is an HTML element named in `names`.
    fn among(&self, names: &[&str]) -> bool {
        self.html().is_some_and(|name| names.contains(&name))
    }

    /// Whether a browser's scope stops at it: one of `SCOPE`, or an `<svg>`'s or `<math>`'s that does (`stops_scope`).
    fn scopes(&self) -> bool {
        match self {
            Self::Html(name) => SCOPE.contains(&name.as_str()),
            Self::Foreign(element) => element.stops_scope(),
        }
    }

    /// Whether it is of a browser's special category: one of `SPECIAL`, or an element of theirs its scope stops at.
    fn special(&self) -> bool {
        match self {
            Self::Html(name) => SPECIAL.contains(&name.as_str()),
            Self::Foreign(element) => element.stops_scope(),
        }
    }
}

/// The elements open outside the element being dropped, the first opened first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Outside {
    open: Vec<Open>,
    /// How many of each name are open, so that a tag that closes none of them reads none of `open`.
    counts: HashMap<String, usize>,
    /// Whether a browser has a form open, which a `<form>` started anew is ignored for. It is set by a form an end tag
    /// may not close, a dropped one that ends at a cell's end, say, and only a `</form>` clears it. Where it errs it is
    /// clear, and a form a browser ignores is dropped, as one always was.
    form: bool,
    /// What `reaches` answered since what is open last changed, as an element's end tags ask it again and again.
    /// `reaches`'s are under `Some(special)`, `adopts`'s under None.
    reached: HashMap<(String, Option<bool>), bool>,
    /// How many times what is open has changed, for what a dropped `<svg>` or `<math>` keeps of its own answers.
    changes: usize,
}

impl Outside {
    /// A start tag read outside any dropped element.
    pub(super) fn start(&mut self, name: &str) {
        if OPENS_NOTHING.contains(&name) {
            // A rule, which a browser opens and closes at once, closes a paragraph first.
            if name == "hr"
                && let Some(p) = self.in_scope("p", &["button"])
            {
                self.truncate(p);
            }
            return;
        }
        if TABLE_STARTS.contains(&name) || name == "table" {
            self.table_part(name);
            return;
        }
        if CLOSES_P.contains(&name)
            && let Some(p) = self.in_scope("p", &["button"])
        {
            self.truncate(p);
        }
        match name {
            _ if HEADINGS.contains(&name) => {
                if self.open.last().is_some_and(|open| open.among(HEADINGS)) {
                    self.truncate(self.open.len() - 1);
                }
            }
            "li" | "dd" | "dt" => {
                let item = |open: &Open| if name == "li" { open.is("li") } else { open.among(&["dd", "dt"]) };
                let stop = self
                    .open
                    .iter()
                    .rposition(|open| item(open) || (open.special() && !open.among(&["address", "div", "p"])));
                if let Some(at) = stop.filter(|at| item(&self.open[*at])) {
                    self.truncate(at);
                }
            }
            // A browser closes the one open by its formatting algorithm, which may leave open what is in it: the
            // tracker takes the element alone off.
            "a" | "nobr" => {
                if let Some(at) = self.formatting(name) {
                    self.remove(at);
                }
            }
            // A button in scope closes, with all opened in it, before another opens.
            "button" => {
                if let Some(at) = self.in_scope("button", &[]) {
                    self.truncate(at);
                }
            }
            "option" | "optgroup" if self.open.last().is_some_and(|open| open.is("option")) => {
                self.truncate(self.open.len() - 1);
            }
            _ => {}
        }
        self.push(name);
    }

    /// A table, or one of a table's parts, opened: what a browser closes first, and the parts it opens by itself.
    fn table_part(&mut self, name: &str) {
        let Some(part) = self.table_part_open() else {
            // A table's part with no table open is ignored, as a <table> opens one.
            if name == "table" {
                if let Some(p) = self.in_scope("p", &["button"]) {
                    self.truncate(p);
                }
                self.push(name);
            }
            return;
        };
        let table = self.open.iter().rposition(|open| open.among(&["table", "template"]));
        match name {
            // In a cell or caption a <table> is one of its own. Anywhere else in a table it closes the table.
            "table" => {
                if self.open[part].among(NOT_IN_A_CELL)
                    && let Some(table) = table.filter(|at| self.open[*at].is("table"))
                {
                    self.truncate(table);
                }
                self.push(name);
            }
            _ => {
                let Some(table) = table.filter(|at| self.open[*at].is("table")) else { return };
                // A row's cell, a section's row, a table's section: what is open past that closes.
                let keep: &[&str] = match name {
                    "td" | "th" => &["tr", "tbody", "thead", "tfoot", "table"],
                    "tr" => &["tbody", "thead", "tfoot", "table"],
                    _ => &["table"],
                };
                let at = self.open[table..].iter().rposition(|open| open.among(keep)).map_or(table, |at| table + at);
                self.truncate(at + 1);
                if matches!(name, "td" | "th" | "tr") && self.open[at].is("table") {
                    self.push("tbody");
                }
                if matches!(name, "td" | "th") && !self.open[at].is("tr") {
                    self.push("tr");
                }
                if name != "col" && name != "colgroup" {
                    self.push(name);
                }
            }
        }
    }

    /// An end tag read outside any dropped element.
    pub(super) fn end(&mut self, name: &str) {
        let Some(at) = self.closes(name) else { return };
        if FORMATTING.contains(&name) && self.open[at + 1..].iter().any(Open::special) {
            // A browser's formatting algorithm moves what each special element holds into a copy of the formatting
            // element, and closes what is open after the last.
            if let Some(from) = self.adopted(at) {
                self.truncate(from);
            }
            self.remove(at);
        } else {
            self.truncate(at);
        }
    }

    /// Where what a browser's formatting algorithm closes at the end tag of the formatting element open at `at`
    /// starts: past the last special element open after it, each of which it moves what is open in into a copy of
    /// the formatting element, one at a time. It gives up after eight and closes nothing.
    fn adopted(&self, at: usize) -> Option<usize> {
        (self.open[at + 1..].iter().filter(|open| open.special()).count() < 8)
            .then(|| self.open[at + 1..].iter().rposition(Open::special).map_or(at, |last| at + 1 + last) + 1)
    }

    /// The element of those open that an end tag `name` closes, read from what is open last, by the reach a browser
    /// gives it.
    fn closes(&self, name: &str) -> Option<usize> {
        match name {
            "br" | "body" | "html" => None,
            "p" => self.in_scope("p", &["button"]),
            "li" => self.in_scope("li", &["ol", "ul"]),
            "template" => self.open.iter().rposition(|open| open.is("template")),
            _ if TABLE_ENDS.contains(&name) => self.in_table_scope(name),
            _ if HEADINGS.contains(&name) => {
                if !HEADINGS.iter().any(|heading| self.is_open(heading)) {
                    return None;
                }
                let at = self.open.iter().rposition(|open| open.among(HEADINGS) || open.scopes())?;
                self.open[at].among(HEADINGS).then_some(at)
            }
            _ if FORMATTING.contains(&name) || BY_SCOPE.contains(&name) => self.in_scope(name, &[]),
            _ => {
                if !self.is_open(name) {
                    return None;
                }
                let at = self.open.iter().rposition(|open| open.is(name) || open.special())?;
                self.open[at].is(name).then_some(at)
            }
        }
    }

    /// Where the last element named `name` open is, if no element of a browser's scope, nor one of `also`, is open
    /// after it.
    fn in_scope(&self, name: &str, also: &[&str]) -> Option<usize> {
        if !self.is_open(name) {
            return None;
        }
        let at = self.open.iter().rposition(|open| open.is(name) || open.scopes() || open.among(also))?;
        self.open[at].is(name).then_some(at)
    }

    /// Where the last element named `name` open is, if no table or template is open after it.
    fn in_table_scope(&self, name: &str) -> Option<usize> {
        if !self.is_open(name) {
            return None;
        }
        let at = self.open.iter().rposition(|open| open.is(name) || open.among(TABLE_SCOPE))?;
        self.open[at].is(name).then_some(at)
    }

    /// Where the formatting element `name` open last is, if none of the `MARKERS` is open after it.
    fn formatting(&self, name: &str) -> Option<usize> {
        if !self.is_open(name) {
            return None;
        }
        let at = self.open.iter().rposition(|open| open.is(name) || open.among(MARKERS))?;
        self.open[at].is(name).then_some(at)
    }

    /// Where the table's part open last is.
    fn table_part_open(&self) -> Option<usize> {
        self.open.iter().rposition(|open| open.among(TABLE_PARTS))
    }

    fn push(&mut self, name: &str) {
        self.changed();
        if self.open.len() < OPEN_LIMIT {
            self.open.push(Open::Html(name.to_owned()));
            *self.counts.entry(name.to_owned()).or_default() += 1;
        }
    }

    /// Opens an element of an `<svg>` or `<math>`, which no rule of a body's closes anything before.
    pub(super) fn push_foreign(&mut self, element: Element) {
        self.changed();
        if self.open.len() < OPEN_LIMIT {
            self.open.push(Open::Foreign(element));
        }
    }

    /// Closes the element open at `at` and all opened after it.
    pub(super) fn truncate(&mut self, at: usize) {
        self.changed();
        for closed in self.open.drain(at..) {
            if let Open::Html(name) = closed
                && let Some(count) = self.counts.get_mut(&name)
            {
                *count -= 1;
            }
        }
    }

    /// Closes the element open at `at` alone.
    fn remove(&mut self, at: usize) {
        self.changed();
        if let Open::Html(name) = self.open.remove(at)
            && let Some(count) = self.counts.get_mut(&name)
        {
            *count -= 1;
        }
    }

    /// What is open is about to change: what was answered of it no longer holds.
    fn changed(&mut self) {
        self.reached.clear();
        self.changes = self.changes.wrapping_add(1);
    }

    /// What is open, the first opened first.
    pub(super) fn open(&self) -> &[Open] {
        &self.open
    }

    /// How many times what is open has changed: an answer read of it holds while this stands.
    pub(super) fn changes(&self) -> usize {
        self.changes
    }

    /// Whether an HTML element named `name` is open.
    pub(super) fn is_open(&self, name: &str) -> bool {
        self.counts.get(name).is_some_and(|count| *count > 0)
    }

    /// Whether a browser reads a `<form>` here as an empty element: in a table, a table's section or a row, outside
    /// a cell or caption, a browser inserts it and closes it at once, and what follows is the table's.
    pub(super) fn form_is_empty(&self) -> bool {
        self.table_part_open().is_some_and(|at| self.open[at].among(NOT_IN_A_CELL))
    }

    /// Whether a table's cell or caption is the table's part open last.
    pub(super) fn in_a_cell(&self) -> bool {
        self.table_part_open().is_some_and(|at| self.open[at].among(&["td", "th", "caption"]))
    }

    /// Whether a table's part is open, outside any template: then the start tag of one of its parts closes the
    /// element being dropped.
    pub(super) fn in_a_table(&self) -> bool {
        self.table_part_open().is_some_and(|at| !self.open[at].is("template"))
    }

    /// Whether the end tag `name`, reaching past the element being dropped, closes one of the elements open outside it,
    /// and the dropped element with it. `special` is whether the element being dropped is of a browser's special
    /// category, past which only an end tag a body closes its element at by scope reaches (`BY_SCOPE`), or a
    /// template's. A formatting element's end tag closes what is open after the last special element open after it (see
    /// `adopted`), so it closes the element being dropped but where that is special itself.
    pub(super) fn reaches(&mut self, name: &str, special: bool) -> bool {
        self.answer(name, Some(special), |outside| outside.reaches_now(name, special))
    }

    /// `ask`'s answer for `name`, kept until what is open changes.
    fn answer(&mut self, name: &str, asked: Option<bool>, ask: impl Fn(&Self) -> bool) -> bool {
        if let Some(reached) = self.reached.get(&(name.to_owned(), asked)) {
            return *reached;
        }
        let reached = ask(self);
        if self.reached.len() >= REACHED_LIMIT {
            self.reached.clear();
        }
        self.reached.insert((name.to_owned(), asked), reached);
        reached
    }

    fn reaches_now(&self, name: &str, special: bool) -> bool {
        if FORMATTING.contains(&name) {
            return !special && self.in_scope(name, &[]).is_some_and(|at| self.adopted(at).is_some());
        }
        // Read as any other end tag, from what is open last, it stops at the special element being dropped.
        if special && !BY_SCOPE.contains(&name) && name != "template" {
            return false;
        }
        self.closes(name).is_some()
    }

    /// Whether the end tag `name` of a formatting element open outside the special element being dropped, in scope
    /// and with no special element open after it, makes the dropped element the one a browser's formatting algorithm
    /// moves what it holds out of, in a way the sanitizer doesn't follow. Past a special element open outside, the
    /// algorithm moves that one, and the dropped element stays as it was in it.
    pub(super) fn adopts(&mut self, name: &str) -> bool {
        self.answer(name, None, |outside| {
            FORMATTING.contains(&name)
                && outside.in_scope(name, &[]).is_some_and(|at| !outside.open[at + 1..].iter().any(Open::special))
        })
    }

    /// A `<form>` read outside any dropped element: whether a browser ignores it, as a form is open, and otherwise that
    /// one is now.
    pub(super) fn form_starts(&mut self) -> bool {
        std::mem::replace(&mut self.form, true)
    }

    /// A `</form>` read, anywhere: a browser forgets the form open.
    pub(super) fn form_ends(&mut self) {
        self.form = false;
    }
}
