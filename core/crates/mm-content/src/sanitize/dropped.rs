//! Where an element the sanitizer drops with all it holds ends.
//!
//! The plain rule is the count: each is skipped to its own end tag, counting the same tag nested in it. Most end
//! there in a browser too: a raw text element can hold no other tag, and a `<template>` nests in itself. Where a
//! browser's tree builder ends one elsewhere, the text after it would be lost, so the sanitizer follows the builder as
//! far as that takes: a `<head>` ends at what a head can't hold, a `<form>`, `<button>` or `<select>` ends, or goes
//! on, as a browser reads one of its own nested in it and its own end tag, what a form left open at its end tag holding
//! what follows, and an `<svg>` or `<math>` ends where a browser breaks out of it to show HTML, or at its end tag read
//! past the HTML it holds in those of its elements that hold HTML. What is open outside
//! the element is `outside`'s: the sanitizer asks it whether a table's part or an end tag that reaches past what the
//! element holds (`closed_by_table`, `passed_by`) closes the element with an ancestor. Where what a browser does turns
//! on what neither follows, it keeps to the end tag: but for what a form left open, which ends before a tag that may
//! close it, as the form's end tag is behind it. Each reading here is Chromium's, with scripting off.

use std::collections::HashMap;

use html5ever::Attribute;

use super::outside::{Open, Outside};

/// The tags a browser keeps in a `<head>`. It ends the head at any other start tag, at text that isn't space outside
/// a raw text element, and at `</body>`, `</html>` and `</br>` as at `</head>`, and reads what ended it as the body's.
/// A `<template>` holds anything, and nothing in it ends the head.
const HEAD_HOLDS: &[&str] = &[
    "base", "basefont", "bgsound", "link", "meta", "title", "noscript", "noframes", "style", "script", "template",
    "head", "html",
];

/// The HTML elements a browser's scope stops at, of those a dropped form, button or select keeps track of: an end
/// tag doesn't reach past one, and the same tag nested behind one is an element of its own. A `<select>` is one too,
/// but a select in a select closes it instead.
const SCOPE: &[&str] = &["template", "table", "object", "applet", "marquee"];

/// The elements of an `<svg>` or `<math>` a browser's scope stops at, in which a start tag is HTML's again, but in
/// an `<annotation-xml>`, which the sanitizer reads as foreign whatever its encoding.
#[rustfmt::skip]
const INTEGRATION_POINTS: &[(&str, &[&str])] = &[
    ("svg", &["foreignobject", "desc", "title"]),
    ("math", &["mi", "mo", "mn", "ms", "mtext", "annotation-xml"]),
];

/// The elements a browser closes by itself before it ends a form, or before another's end tag.
const IMPLIED: &[&str] = &["dd", "dt", "li", "optgroup", "option", "p", "rb", "rp", "rt", "rtc"];

/// Start tags that leave nothing open in a form: the void elements, and those a browser ignores in a body.
const OPENS_NOTHING: &[&str] = &[
    "area", "base", "basefont", "bgsound", "br", "col", "embed", "frame", "hr", "image", "img", "input", "keygen",
    "link", "meta", "param", "source", "track", "wbr", "html", "head", "body", "frameset", "caption", "colgroup",
    "tbody", "tfoot", "thead", "tr", "td", "th",
];

/// Start tags that close a `<p>` open in reach before a browser opens them.
#[rustfmt::skip]
const CLOSES_P: &[&str] = &[
    "address", "article", "aside", "blockquote", "center", "details", "dialog", "dir", "div", "dl", "fieldset",
    "figcaption", "figure", "footer", "header", "hgroup", "main", "menu", "nav", "ol", "p", "search", "section",
    "summary", "ul", "h1", "h2", "h3", "h4", "h5", "h6", "pre", "listing", "plaintext", "xmp", "li", "dd", "dt",
];

/// The headings, any of which ends any other.
const HEADINGS: &[&str] = &["h1", "h2", "h3", "h4", "h5", "h6"];

/// The formatting elements: a browser opens one again after an end tag closes it with another, and moves what is
/// open after one its own end tag closes, neither of which the sanitizer follows.
const FORMATTING: &[&str] =
    &["a", "b", "big", "code", "em", "font", "i", "nobr", "s", "small", "strike", "strong", "tt", "u"];

/// The special elements a form can hold open, of those the sanitizer keeps track of: an end tag of one closes all
/// open after it, and another end tag doesn't reach past one.
#[rustfmt::skip]
const SPECIAL: &[&str] = &[
    "address", "article", "aside", "blockquote", "button", "center", "dd", "details", "dialog", "dir", "div", "dl",
    "dt", "fieldset", "figcaption", "figure", "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "header",
    "hgroup", "iframe", "li", "listing", "main", "menu", "nav", "noembed", "noframes", "noscript", "ol", "p",
    "plaintext", "pre", "script", "search", "section", "style", "summary", "textarea", "title", "ul", "xmp",
];

/// The special elements whose end tag a body reads as any other's, from what is open last back to the first special
/// element: those a browser reads as raw text, and a `<noscript>`, whose content it reads as markup with scripting off.
const ANY_OTHER: &[&str] =
    &["iframe", "noembed", "noframes", "noscript", "plaintext", "script", "style", "textarea", "title", "xmp"];

/// The start tags a browser breaks out of an `<svg>` or `<math>` at, but in one of their integration points: it
/// closes what is open of theirs and reads the tag as HTML's. A `<font>` breaks out with a color, face or size.
#[rustfmt::skip]
const BREAKOUT: &[&str] = &[
    "b", "big", "blockquote", "body", "br", "center", "code", "dd", "div", "dl", "dt", "em", "embed", "h1", "h2",
    "h3", "h4", "h5", "h6", "head", "hr", "i", "img", "li", "listing", "menu", "meta", "nobr", "ol", "p", "pre",
    "ruby", "s", "small", "span", "strong", "strike", "sub", "sup", "table", "tt", "u", "ul", "var",
];

/// The names of an `<svg>`'s elements written with capitals, which a browser gives an end tag in an `<svg>`.
#[rustfmt::skip]
const SVG_CASED: &[&str] = &[
    "altglyph", "altglyphdef", "altglyphitem", "animatecolor", "animatemotion", "animatetransform", "clippath",
    "feblend", "fecolormatrix", "fecomponenttransfer", "fecomposite", "feconvolvematrix", "fediffuselighting",
    "fedisplacementmap", "fedistantlight", "fedropshadow", "feflood", "fefunca", "fefuncb", "fefuncg", "fefuncr",
    "fegaussianblur", "feimage", "femerge", "femergenode", "femorphology", "feoffset", "fepointlight",
    "fespecularlighting", "fespotlight", "fetile", "feturbulence", "foreignobject", "glyphref", "lineargradient",
    "radialgradient", "textpath",
];

/// How many elements open in a form, button, select, svg or math the sanitizer keeps track of. Past that it keeps to
/// the end tag.
const OPEN_LIMIT: usize = 256;

/// How many end tags' readings back a dropped `<svg>` or `<math>` keeps (`Foreign::reads`).
const READ_LIMIT: usize = 1024;

/// An element dropped with all it holds, and what of its content decides where it ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Dropped {
    /// One that ends at its end tag, counting how deep the same tag is nested in it.
    Counted { tag: &'static str, depth: usize },
    /// A `<head>`, which ends where a browser ends it (see `HEAD_HOLDS`), and how deep in `<template>`s it is.
    Head { templates: usize },
    /// A `<button>` or `<select>`, what is open in it as far as that decides where it ends, and how deep the count
    /// of its tag stands.
    Control { tag: &'static str, inside: Opened, depth: usize },
    /// A `<form>`: see `Form`.
    Form(Form),
    /// An `<svg>` or `<math>`: see `Foreign`.
    Foreign(Foreign),
}

/// A dropped `<form>`. A browser ignores a form nested in a form but in a `<template>`, and at the form's end tag
/// takes the form alone off what is open, or, where the end tag doesn't reach it, forgets it. Taken off, what it left
/// open is still in it, and holds what follows to where the last of that closes: the sanitizer follows it there
/// (`detached`). Forgotten, the form ends where an element the sanitizer doesn't follow ends, maybe one of its
/// ancestors, so the sanitizer keeps to the end tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Form {
    /// What is open in the form, as far as that decides where it ends.
    inside: Opened,
    /// How deep the count of `<form>` and `</form>` stands.
    depth: usize,
    /// Whether what is open in the form is past telling: an end tag a browser may read otherwise.
    lost: bool,
    /// Whether the form's end tag has taken it off what is open, leaving `inside` open in it. The form ends where
    /// the last of that closes, or, where a tag may close it in a way the sanitizer doesn't follow (an ancestor's end
    /// tag, a cell of the table the form is in), before that tag: so it shows more than a browser, if it errs, and
    /// never loses the rest of the message.
    detached: bool,
}

/// What is open in a dropped form, button or select, as far as it decides where that ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Inside {
    /// An element in `SCOPE`, a `<select>` in a form or button, an `<svg>` or `<math>`, in which every tag is an
    /// element of theirs, or one of their `INTEGRATION_POINTS`.
    Wall(&'static str),
    /// The dropped element's own tag, nested in it.
    Again,
    /// The dropped element's own tag in an `<svg>` or `<math>`, an element of theirs.
    Foreign,
    /// Any other element open in a form or button, while nothing above is open in it.
    Open(String),
}

/// What is open in a dropped form, button or select, the first opened first, and where each kind of it stands, so that
/// a tag is answered without reading all that is open: a crafted message can hold `OPEN_LIMIT` open and write a tag
/// for every few of its characters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Opened {
    items: Vec<Inside>,
    /// Where each name open as `Inside::Open` stands, in order.
    names: HashMap<String, Vec<usize>>,
    /// Where each wall stands, in order.
    walls: HashMap<&'static str, Vec<usize>>,
    /// Where what isn't `Inside::Open` stands, and of that what a browser's scope stops at (`blocks`).
    closed: Vec<usize>,
    blocking: Vec<usize>,
    /// Where the special elements, those an item reads back past but an address, div or p, the lists, the headings
    /// and the formatting elements open as `Inside::Open` stand.
    special: Vec<usize>,
    stops_items: Vec<usize>,
    lists: Vec<usize>,
    headings: Vec<usize>,
    formatting: Vec<usize>,
    /// How many are an `<svg>` or `<math>`, or the element's own tag in one.
    foreign: usize,
}

impl Opened {
    fn len(&self) -> usize {
        self.items.len()
    }

    fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    fn last(&self) -> Option<&Inside> {
        self.items.last()
    }

    fn push(&mut self, open: Inside) {
        let at = self.items.len();
        match &open {
            Inside::Open(name) => {
                let name = name.as_str();
                self.names.entry(name.to_owned()).or_default().push(at);
                for (holds, kind) in [
                    (SPECIAL.contains(&name), &mut self.special),
                    (SPECIAL.contains(&name) && !matches!(name, "address" | "div" | "p"), &mut self.stops_items),
                    (matches!(name, "ol" | "ul"), &mut self.lists),
                    (HEADINGS.contains(&name), &mut self.headings),
                    (FORMATTING.contains(&name), &mut self.formatting),
                ] {
                    if holds {
                        kind.push(at);
                    }
                }
            }
            other => {
                self.closed.push(at);
                if blocks(other) {
                    self.blocking.push(at);
                }
                if let Inside::Wall(wall) = other {
                    self.walls.entry(wall).or_default().push(at);
                }
                if matches!(other, Inside::Wall("svg" | "math") | Inside::Foreign) {
                    self.foreign += 1;
                }
            }
        }
        self.items.push(open);
    }

    /// Closes what is open last.
    fn pop(&mut self) -> Option<Inside> {
        let open = self.items.pop()?;
        let here = self.items.len();
        let off = |kind: &mut Vec<usize>| {
            if kind.last() == Some(&here) {
                kind.pop();
            }
        };
        match &open {
            Inside::Open(name) => {
                if let Some(kind) = self.names.get_mut(name) {
                    off(kind);
                    if kind.is_empty() {
                        self.names.remove(name);
                    }
                }
                for kind in [
                    &mut self.special,
                    &mut self.stops_items,
                    &mut self.lists,
                    &mut self.headings,
                    &mut self.formatting,
                ] {
                    off(kind);
                }
            }
            other => {
                off(&mut self.closed);
                off(&mut self.blocking);
                if let Inside::Wall(wall) = other
                    && let Some(kind) = self.walls.get_mut(wall)
                {
                    off(kind);
                    if kind.is_empty() {
                        self.walls.remove(wall);
                    }
                }
                if matches!(other, Inside::Wall("svg" | "math") | Inside::Foreign) {
                    self.foreign -= 1;
                }
            }
        }
        Some(open)
    }

    /// Closes what is open at `at` and all after it.
    fn truncate(&mut self, at: usize) {
        while self.items.len() > at {
            self.pop();
        }
    }

    /// Keeps only what `keep` takes.
    fn retain(&mut self, keep: impl Fn(&Inside) -> bool) {
        let items = std::mem::take(self);
        for open in items.items {
            if keep(&open) {
                self.push(open);
            }
        }
    }

    /// Where the last element open as `Inside::Open` named `name` stands.
    fn last_named(&self, name: &str) -> Option<usize> {
        self.names.get(name).and_then(|at| at.last().copied())
    }

    /// Where the last wall `wall` stands.
    fn last_wall(&self, wall: &str) -> Option<usize> {
        self.walls.get(wall).and_then(|at| at.last().copied())
    }

    /// Whether a wall `wall` is open.
    fn has_wall(&self, wall: &str) -> bool {
        self.walls.contains_key(wall)
    }

    /// Whether an HTML end tag `name` is read against what is open as `Inside::Open`: all that is open is that, or
    /// all but the `<svg>`s and `<math>`s open last, which a browser reads such an end tag past (`reaches_past_special`),
    /// but one that may name an element of theirs it doesn't follow.
    fn reads(&self, name: &str) -> bool {
        let foreign = self.closed.len();
        self.closed.is_empty()
            || (self.foreign == foreign
                && self.closed.first() == Some(&(self.items.len() - foreign))
                && reaches_past_special(name)
                && !matches!(name, "a" | "font"))
    }

    /// Whether what a browser's scope stops at stands after `at`.
    fn blocked_after(&self, at: usize) -> bool {
        self.blocking.last().is_some_and(|last| *last > at)
    }
}

/// What a tag does to the element being dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    /// It is part of what is dropped.
    Within,
    /// It ends the element, and is dropped with it.
    Ends,
    /// It ends the element, and is read as what follows it.
    EndsBefore,
}

/// Where a browser finds the dropped element's own tag, reading back from what is open last.
enum Reach {
    /// The dropped element itself.
    Root,
    /// One of its own nested in it, at this place.
    Nested(usize),
    /// Neither: a wall stands between.
    Blocked,
}

impl Dropped {
    /// The element `tag` starts, dropped with all it holds. `attrs` are its attributes.
    pub(super) fn new(tag: &'static str, attrs: &[Attribute]) -> Self {
        match tag {
            "head" => Self::Head { templates: 0 },
            "button" | "select" => Self::Control { tag, inside: Opened::default(), depth: 1 },
            "form" => Self::Form(Form { inside: Opened::default(), depth: 1, lost: false, detached: false }),
            "svg" | "math" => {
                let mut open = Outside::default();
                open.push_foreign(Element::new(tag, tag == "math", attrs));
                Self::Foreign(Foreign { root: tag, open, depth: 1, reads: HashMap::new(), read_at: 0 })
            }
            _ => Self::Counted { tag, depth: 1 },
        }
    }

    /// Whether the tokenizer is in foreign content: in an `<svg>` or `<math>`, no tag switches it to raw text, a tag
    /// written to close itself does, and a CDATA section is one.
    pub(super) fn foreign(&self) -> bool {
        match self {
            Self::Counted { tag, .. } => is_foreign(tag),
            Self::Head { .. } => false,
            Self::Control { inside, .. } | Self::Form(Form { inside, .. }) => in_foreign(inside),
            Self::Foreign(foreign) => matches!(foreign.open.open().last(), Some(Open::Foreign(_))),
        }
    }

    /// Whether a browser reads the start tag `name` as foreign: written to close itself, it is closed at once, and it
    /// switches the tokenizer to no raw text. In an `<svg>`'s or `<math>`'s element that holds HTML a start tag is
    /// HTML's, though the tokenizer reads a CDATA section there (`foreign`).
    pub(super) fn foreign_start(&self, name: &str) -> bool {
        match self {
            Self::Foreign(foreign) => !foreign.html_here(name),
            _ => self.foreign(),
        }
    }

    /// Whether this is a `<head>` outside any `<template>` in it: its style sheets are kept, and text that isn't
    /// space ends it.
    pub(super) fn is_bare_head(&self) -> bool {
        matches!(self, Self::Head { templates: 0 })
    }

    /// A start tag read in the element, with its attributes.
    pub(super) fn start(&mut self, name: &str, self_closing: bool, attrs: &[Attribute]) -> Step {
        // In foreign content a tag written to close itself is closed at once.
        let counts = !(self.foreign_start(name) && self_closing);
        let (tag, inside, depth) = match self {
            Self::Counted { tag, depth } => {
                if name == *tag && counts {
                    *depth += 1;
                }
                return Step::Within;
            }
            Self::Head { templates } => {
                if name == "template" {
                    *templates += 1;
                } else if *templates == 0 && !HEAD_HOLDS.contains(&name) {
                    return Step::EndsBefore;
                }
                return Step::Within;
            }
            Self::Control { tag, inside, depth } => {
                if name == *tag && counts {
                    *depth += 1;
                }
                let step = control_start(tag, inside, name, self_closing, attrs);
                if step != Step::Within {
                    return step;
                }
                (*tag, inside, *depth)
            }
            Self::Form(form) => {
                if name == "form" && counts {
                    form.depth += 1;
                }
                let next = form.start(name, self_closing, attrs);
                if !matches!(next, Next::Step(Step::Within)) {
                    let depth = form.depth;
                    return self.next(next, "form", depth);
                }
                ("form", &mut form.inside, form.depth)
            }
            Self::Foreign(foreign) => {
                // A root's tag written to close itself is closed at once, read as foreign or as HTML alike.
                if name == foreign.root && !self_closing {
                    foreign.depth += 1;
                }
                let next = foreign.start(name, self_closing, attrs);
                let (root, depth) = (foreign.root, foreign.depth);
                return self.next(next, root, depth);
            }
        };
        if inside.len() <= OPEN_LIMIT {
            return Step::Within;
        }
        self.next(Next::Counted, tag, depth)
    }

    /// An end tag read in the element.
    pub(super) fn end(&mut self, name: &str) -> Step {
        match self {
            Self::Counted { tag, depth } => {
                if name == *tag {
                    *depth -= 1;
                    if *depth == 0 {
                        return Step::Ends;
                    }
                }
                Step::Within
            }
            Self::Head { templates } => match name {
                "template" if *templates > 0 => {
                    *templates -= 1;
                    Step::Within
                }
                "head" | "body" | "html" if *templates == 0 => Step::Ends,
                // A </br> is the body's <br>.
                "br" if *templates == 0 => Step::EndsBefore,
                _ => Step::Within,
            },
            Self::Control { tag, inside, depth } => {
                if name == *tag {
                    *depth = depth.saturating_sub(1);
                }
                control_end(tag, inside, name)
            }
            Self::Form(form) => {
                if name == "form" {
                    form.depth = form.depth.saturating_sub(1);
                }
                let next = form.end(name);
                let depth = form.depth;
                self.next(next, "form", depth)
            }
            Self::Foreign(foreign) => {
                if name == foreign.root {
                    foreign.depth = foreign.depth.saturating_sub(1);
                }
                let next = foreign.end(name);
                let (root, depth) = (foreign.root, foreign.depth);
                self.next(next, root, depth)
            }
        }
    }

    /// Whether a table's part, a cell or row or the table itself, closes the element where a browser has one open
    /// outside it: as an HTML element in a table's cell, row or section, it is closed with that, but where a table
    /// or template of its own stands between. `start` is whether it is the part's start tag, which is foreign in an
    /// `<svg>` or `<math>`, but in the HTML one holds. A `<table>`'s closes a `<select>`, and, where no cell or
    /// caption is open (`in_a_cell`), the table the element stands in.
    pub(super) fn closed_by_table(&mut self, name: &str, start: bool, in_a_cell: bool) -> bool {
        if start && name == "table" && in_a_cell {
            return matches!(self, Self::Control { tag: "select", .. });
        }
        let walled =
            |inside: &Opened| inside.has_wall("table") || inside.has_wall("template") || (start && in_foreign(inside));
        match self {
            Self::Counted { tag, .. } => *tag != "template",
            Self::Head { .. } => false,
            Self::Control { inside, .. } | Self::Form(Form { inside, .. }) => !walled(inside),
            Self::Foreign(foreign) => foreign.closed_by_table(name, start),
        }
    }

    /// Whether the end tag `name` reaches past the element, as nothing open in it answers it, and whether the
    /// element is of a browser's special category then. Only where what is open in it tells.
    pub(super) fn passed_by(&mut self, name: &str) -> Option<bool> {
        match self {
            Self::Foreign(foreign) => foreign.passed_by(name).then_some(false),
            Self::Form(form) if !form.detached && name != "form" => form.passed_by(name).then_some(true),
            Self::Control { tag: "button", inside, .. } => (name != "button"
                && inside.reads(name)
                && answering(inside, name).is_none()
                && !ignores(inside, name, true))
            .then_some(true),
            _ => None,
        }
    }

    /// A formatting element's end tag past the element, a form or button still open, has run a browser's formatting
    /// algorithm on it (`Outside::adopts`): it moves what is open in the element into a copy of the formatting element,
    /// and where none of that is special, the algorithm's next round closes all of it. Otherwise where a form ends is
    /// past telling, and it keeps to its end tag.
    pub(super) fn adopted(&mut self) {
        let (inside, lost) = match self {
            Self::Form(form) => (&mut form.inside, Some(&mut form.lost)),
            Self::Control { tag: "button", inside, .. } => (inside, None),
            _ => return,
        };
        if inside.special.is_empty() && inside.blocking.is_empty() {
            inside.truncate(0);
        } else if let Some(lost) = lost {
            *lost = true;
        }
    }

    /// Where `next` leaves the element: past telling, it goes on to the end tag of `tag` that ends it by the count,
    /// `depth` deep.
    fn next(&mut self, next: Next, tag: &'static str, depth: usize) -> Step {
        match next {
            Next::Step(step) => step,
            Next::Counted if depth == 0 => Step::Ends,
            Next::Counted => {
                *self = Self::Counted { tag, depth };
                Step::Within
            }
        }
    }
}

/// How a browser answers an end tag in a form, as far as what is open in the form tells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    /// It closes an element open in the form.
    Closed,
    /// It closes nothing.
    Ignored,
    /// Nothing open in the form answers it, and it may reach past that, to one of the form's ancestors.
    Unanswered,
}

/// What a tag leads to in an element whose end the sanitizer may stop telling.
enum Next {
    /// The element goes on, or ends.
    Step(Step),
    /// Where it ends is past telling: it ends at the end tag that ends it by the count.
    Counted,
}

/// A dropped `<svg>` or `<math>`. A browser ends one at its end tag, and at the start of the HTML it breaks out of
/// one to show: a paragraph, a table, a line break, text in bold, and the like (see `BREAKOUT`). In those of its
/// elements that hold HTML, its integration points (`Kind`), it reads HTML by a body's rules, which `Outside` follows
/// here as it does outside the element: an `<svg>` or `<math>` opened in that HTML is one of the root's elements again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Foreign {
    /// `svg` or `math`.
    root: &'static str,
    /// What is open in it, the root first: its elements, and the HTML open in those that hold it.
    open: Outside,
    /// How deep the count of the root's tag stands.
    depth: usize,
    /// What reading back answered each end tag since what is open last changed (`Outside::changes`, as it stood at
    /// `read_at`): a crafted message can hold `OPEN_LIMIT` open and write an end tag for every few of its characters.
    reads: HashMap<String, ReadBack>,
    read_at: usize,
}

/// Where reading back for an end tag stops in a dropped `<svg>` or `<math>` (`Foreign::read_back`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReadBack {
    /// At the element of theirs of that name open at this place, the root's being 0.
    Element(usize),
    /// At HTML, which reads the tag by a body's rules.
    Html,
    /// Past the root, and whether an element of theirs a browser's scope stops at is open.
    Past { stopped: bool },
}

/// An element of an `<svg>` or `<math>` open in one being dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Element {
    name: String,
    /// Whether it is a `<math>`'s element, not an `<svg>`'s.
    math: bool,
    kind: Kind,
}

/// How a browser reads a start tag in an element of an `<svg>` or `<math>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// As foreign.
    Plain,
    /// As HTML: an HTML integration point.
    Html,
    /// As HTML, but `<mglyph>` and `<malignmark>`: a MathML text integration point.
    Text,
    /// As foreign, but an `<svg>`: an `<annotation-xml>` that isn't an HTML integration point.
    Annotation,
}

impl Element {
    fn new(name: &str, math: bool, attrs: &[Attribute]) -> Self {
        let html_encoding = || {
            attrs.iter().any(|attr| {
                &*attr.name.local == "encoding"
                    && (attr.value.eq_ignore_ascii_case("text/html")
                        || attr.value.eq_ignore_ascii_case("application/xhtml+xml"))
            })
        };
        let kind = match (math, name) {
            (false, "foreignobject" | "desc" | "title") => Kind::Html,
            (true, "mi" | "mo" | "mn" | "ms" | "mtext") => Kind::Text,
            (true, "annotation-xml") if html_encoding() => Kind::Html,
            (true, "annotation-xml") => Kind::Annotation,
            _ => Kind::Plain,
        };
        Self { name: name.to_owned(), math, kind }
    }

    /// Whether a browser's scope stops at it, which makes it special too: an element that holds HTML, and any
    /// `<annotation-xml>`.
    pub(super) fn stops_scope(&self) -> bool {
        self.kind != Kind::Plain
    }

    /// Whether a browser closes it as it breaks out to HTML: one in which a start tag is foreign.
    fn broken_out_of(&self) -> bool {
        matches!(self.kind, Kind::Plain | Kind::Annotation)
    }
}

impl Foreign {
    /// Whether a browser reads the start tag `name` as HTML where it stands, without breaking out: in HTML, and in
    /// an element of the `<svg>`'s or `<math>`'s that holds it.
    fn html_here(&self, name: &str) -> bool {
        match self.open.open().last() {
            Some(Open::Html(_)) => true,
            Some(Open::Foreign(element)) => match element.kind {
                Kind::Html => true,
                Kind::Text => !matches!(name, "mglyph" | "malignmark"),
                Kind::Annotation => name == "svg",
                Kind::Plain => false,
            },
            None => false,
        }
    }

    /// A start tag read in the `<svg>` or `<math>`.
    fn start(&mut self, name: &str, self_closing: bool, attrs: &[Attribute]) -> Next {
        if self.html_here(name) {
            if is_foreign(name) {
                // A body opens an <svg> or <math> as foreign, and closes an <svg/> or <math/> at once.
                if !self_closing {
                    self.open.push_foreign(Element::new(name, name == "math", attrs));
                }
            } else {
                self.open.start(name);
            }
        } else if breaks_out(name, attrs) {
            if !self.break_out() {
                return Next::Step(Step::EndsBefore);
            }
            self.open.start(name);
        } else if !self_closing {
            let math = matches!(self.open.open().last(), Some(Open::Foreign(element)) if element.math);
            self.open.push_foreign(Element::new(name, math, attrs));
        }
        // Past that, `Outside` opens no more.
        if self.open.open().len() >= OPEN_LIMIT { Next::Counted } else { Next::Step(Step::Within) }
    }

    /// An end tag read in the `<svg>` or `<math>`. In an element of theirs a browser reads back to the last element of
    /// that name, which it closes, and breaks out of them at a `</p>` or `</br>`. Reading back to HTML, or in HTML, it
    /// reads the tag by a body's rules, which close nothing past an element of theirs that holds HTML, but a
    /// template's end tag, which `passed_by` answers.
    fn end(&mut self, name: &str) -> Next {
        if matches!(name, "p" | "br") {
            if !matches!(self.open.open().last(), Some(Open::Html(_))) && !self.break_out() {
                return Next::Step(Step::EndsBefore);
            }
            self.open.end(name);
            return Next::Step(Step::Within);
        }
        match self.read_back(name) {
            ReadBack::Element(0) => Next::Step(Step::Ends),
            ReadBack::Element(at) => {
                self.open.truncate(at);
                Next::Step(Step::Within)
            }
            ReadBack::Html => {
                self.open.end(name);
                Next::Step(Step::Within)
            }
            ReadBack::Past { .. } => Next::Step(Step::Within),
        }
    }

    /// Where reading back for the end tag `name`, from what is open last, stops: at an element of theirs of that
    /// name, or at HTML. Where an `<svg>`'s element is open last a browser gives the end tag of an `<svg>`'s element's
    /// name that name's own case (`SVG_CASED`), and compares names by case: so `</foreignObject>` closes a
    /// `<foreignObject>` only from an `<svg>`'s element, and a `<math>`'s element of that name only from a `<math>`'s.
    fn read_back(&mut self, name: &str) -> ReadBack {
        if self.read_at != self.open.changes() {
            self.reads.clear();
            self.read_at = self.open.changes();
        }
        if let Some(read) = self.reads.get(name) {
            return *read;
        }
        let open = self.open.open();
        let cased = SVG_CASED.contains(&name);
        let in_svg = matches!(open.last(), Some(Open::Foreign(element)) if !element.math);
        let at = open.iter().rposition(|open| match open {
            Open::Foreign(element) => element.name == name && !(cased && element.math == in_svg),
            Open::Html(_) => true,
        });
        let read = match at {
            Some(at) if matches!(open[at], Open::Html(_)) => ReadBack::Html,
            Some(at) => ReadBack::Element(at),
            None => ReadBack::Past {
                stopped: open.iter().any(|open| matches!(open, Open::Foreign(element) if element.stops_scope())),
            },
        };
        if self.reads.len() >= READ_LIMIT {
            self.reads.clear();
        }
        self.reads.insert(name.to_owned(), read);
        read
    }

    /// Whether a table's part closes the `<svg>` or `<math>` with the cell, row or section it stands in: its start tag
    /// read as HTML, and its end tag, but where an element of theirs of that name answers it first; neither where a
    /// table or template is open in the HTML it holds.
    fn closed_by_table(&mut self, name: &str, start: bool) -> bool {
        if self.open.is_open("table") || self.open.is_open("template") {
            return false;
        }
        if start {
            return self.html_here(name) || breaks_out(name, &[]);
        }
        !matches!(self.read_back(name), ReadBack::Element(_))
    }

    /// Whether the end tag `name` reaches past the `<svg>` or `<math>`, as nothing open in it answers it. Past an
    /// element of theirs that stops a browser's scope only a template's does. In an `<svg>`'s element a browser reads
    /// an end tag of an `<svg>`'s element's name by that name's own case, which matches no HTML element.
    fn passed_by(&mut self, name: &str) -> bool {
        if matches!(name, "p" | "br") {
            return false;
        }
        match self.read_back(name) {
            ReadBack::Html => name == "template" && !self.open.is_open("template"),
            ReadBack::Element(_) => false,
            ReadBack::Past { stopped: true } => name == "template",
            ReadBack::Past { stopped: false } => {
                let in_svg = matches!(self.open.open().last(), Some(Open::Foreign(element)) if !element.math);
                !(in_svg && SVG_CASED.contains(&name))
            }
        }
    }

    /// HTML a browser breaks out to: it closes what is open of theirs to the last element that holds HTML, or to
    /// HTML, and reads the tag there, or past the root. Whether anything is left open.
    fn break_out(&mut self) -> bool {
        let kept = self
            .open
            .open()
            .iter()
            .rposition(|open| !matches!(open, Open::Foreign(element) if element.broken_out_of()));
        if let Some(at) = kept {
            self.open.truncate(at + 1);
        }
        kept.is_some()
    }
}

impl Form {
    /// A start tag read in the form.
    fn start(&mut self, name: &str, self_closing: bool, attrs: &[Attribute]) -> Next {
        if self.detached {
            return self.start_detached(name, self_closing, attrs);
        }
        if open_foreign("form", &mut self.inside, name, self_closing, attrs) {
            return Next::Step(Step::Within);
        }
        if matches!(name, "select" | "input") {
            select_or_input(&mut self.inside, name);
            return Next::Step(Step::Within);
        }
        if let Some(wall) = SCOPE.iter().find(|wall| **wall == name) {
            self.inside.push(Inside::Wall(wall));
            return Next::Step(Step::Within);
        }
        if name == "form" {
            // A browser ignores a form in a form, but in a <template>.
            if self.inside.has_wall("template") {
                self.inside.push(Inside::Again);
            }
            return Next::Step(Step::Within);
        }
        if !self.all_open() {
            return Next::Step(Step::Within);
        }
        self.close_before(name);
        if !OPENS_NOTHING.contains(&name) {
            self.inside.push(Inside::Open(name.to_owned()));
        }
        Next::Step(Step::Within)
    }

    /// A start tag read in what a detached form left open. Where it may close what the sanitizer doesn't follow, the
    /// form ends before it.
    fn start_detached(&mut self, name: &str, self_closing: bool, attrs: &[Attribute]) -> Next {
        const BEFORE: Next = Next::Step(Step::EndsBefore);
        const WITHIN: Next = Next::Step(Step::Within);
        if open_foreign("form", &mut self.inside, name, self_closing, attrs) {
            return WITHIN;
        }
        // HTML that broke out of an <svg> or <math> past all the form left open.
        if self.inside.is_empty() {
            return BEFORE;
        }
        if matches!(name, "select" | "input") {
            select_or_input(&mut self.inside, name);
            return WITHIN;
        }
        if let Some(wall) = SCOPE.iter().find(|wall| **wall == name) {
            self.inside.push(Inside::Wall(wall));
            return WITHIN;
        }
        if !self.all_open() {
            return WITHIN;
        }
        match name {
            // A form opened anew, which the sanitizer drops on its own; a cell, row or part of the table the form
            // may stand in, whose start closes all open in the cell; and a ruby's, which closes what a browser
            // closes by itself.
            "form" | "caption" | "col" | "colgroup" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr" | "rb"
            | "rp" | "rt" | "rtc" => return BEFORE,
            // A list item closes the one open, reading back past any but a special element.
            "li" | "dd" | "dt" => {
                let items = if name == "li" { &["li"][..] } else { &["dd", "dt"][..] };
                let open = items.iter().filter_map(|item| self.inside.last_named(item)).max();
                let stop = [self.inside.stops_items.last(), self.inside.closed.last()].into_iter().flatten().max();
                match (open, stop) {
                    // Read back past all the form left open, it may close one of the form's ancestors.
                    (None, None) => return BEFORE,
                    // An item is special itself: one stands last where nothing special stands after it.
                    (Some(at), stop) if stop.is_none_or(|stop| *stop <= at) => self.close_through(at, false),
                    _ => {}
                }
            }
            // An option or optgroup closes an option open last.
            "option" | "optgroup" => {
                if matches!(self.inside.last(), Some(Inside::Open(open)) if open == "option") {
                    self.inside.pop();
                }
            }
            _ => {}
        }
        // An <a> or <nobr> closes another, which may be one of the form's ancestors where none is open in it. (No
        // <p> is: a form's start tag closes the one in reach.)
        if matches!(name, "a" | "nobr") && self.last_open(name).is_none() {
            return BEFORE;
        }
        self.close_before(name);
        if self.lost || self.inside.is_empty() {
            return BEFORE;
        }
        if !OPENS_NOTHING.contains(&name) {
            self.inside.push(Inside::Open(name.to_owned()));
        }
        WITHIN
    }

    fn all_open(&self) -> bool {
        all_open(&self.inside)
    }

    /// What a browser closes in the form before it opens `name`.
    fn close_before(&mut self, name: &str) {
        if matches!(name, "a" | "nobr") {
            // A browser closes the one open as it does at its end tag.
            if let Some(open) = self.last_open(name) {
                self.close_through(open, true);
            }
            return;
        }
        if name == "button" {
            if let Some(open) = self.last_open("button") {
                self.close_through(open, false);
            }
            return;
        }
        if CLOSES_P.contains(&name)
            && let Some(p) = self.last_open("p")
            && self.last_open("button") < Some(p)
        {
            pop_implied(&mut self.inside, "p");
            self.close_through(p, false);
        }
        if HEADINGS.contains(&name)
            && matches!(self.inside.last(), Some(Inside::Open(open)) if HEADINGS.contains(&open.as_str()))
        {
            self.inside.pop();
        }
    }

    /// An end tag read in the form.
    fn end(&mut self, name: &str) -> Next {
        if self.detached {
            return self.end_detached(name);
        }
        if close_foreign("form", &mut self.inside, name) {
            return Next::Step(Step::Within);
        }
        if name == "form" {
            return self.own_end();
        }
        if !close_wall(&mut self.inside, name) && self.inside.reads(name) {
            self.close_open(name);
        }
        Next::Step(Step::Within)
    }

    /// An end tag read in what a detached form left open. It ends the form where it closes the last of that, and
    /// before it where it may close one of the form's ancestors.
    fn end_detached(&mut self, name: &str) -> Next {
        if close_foreign("form", &mut self.inside, name) {
            return self.left_open();
        }
        // A </p> or </br> that broke out of an <svg> or <math> past all the form left open, as a start tag does.
        if self.inside.is_empty() {
            return Next::Step(Step::EndsBefore);
        }
        // Read as HTML's, it may reach past the <svg> or <math> it was in.
        if self.inside.foreign > 0 {
            return Next::Step(Step::EndsBefore);
        }
        // A browser has forgotten the form: its end tag is nothing, as a </br> is a <br>.
        if matches!(name, "form" | "br") || close_wall(&mut self.inside, name) || !self.all_open() {
            return Next::Step(Step::Within);
        }
        match self.close_open(name) {
            Answer::Closed => self.left_open(),
            Answer::Ignored => Next::Step(Step::Within),
            Answer::Unanswered => Next::Step(Step::EndsBefore),
        }
    }

    /// Where a detached form stands once a tag has closed some of what it left open: it ends with the last of that,
    /// and where what is open is past telling.
    fn left_open(&self) -> Next {
        if self.inside.is_empty() || self.lost { Next::Step(Step::Ends) } else { Next::Step(Step::Within) }
    }

    /// An end tag of an element open in the form, while nothing above is open in it. A browser ignores one nothing
    /// open answers in the form, or, for a `</p>`, opens a `<p>` and closes it at once, but where it reaches past all
    /// that is open in the form, to the form's ancestors.
    fn close_open(&mut self, name: &str) -> Answer {
        let Some(at) = self.answering(name) else {
            return if ignores(&self.inside, name, !self.detached) { Answer::Ignored } else { Answer::Unanswered };
        };
        if FORMATTING.contains(&name) {
            self.close_through(at, true);
            return Answer::Closed;
        }
        // A </p> doesn't reach past a <button>, a </li> past a list, nor any other end tag past a special element.
        let stopped = match name {
            "p" => self.inside.last_named("button"),
            "li" => self.inside.lists.last().copied(),
            _ if SPECIAL.contains(&name) && !ANY_OTHER.contains(&name) => None,
            _ => self.inside.special.last().copied(),
        };
        if stopped.is_some_and(|stop| stop > at) {
            return Answer::Ignored;
        }
        self.close_through(at, false);
        Answer::Closed
    }

    fn answering(&self, name: &str) -> Option<usize> {
        answering(&self.inside, name)
    }

    /// Whether the end tag `name` reaches past all that is open in the form, which nothing open in it answers, to
    /// the form itself.
    fn passed_by(&self, name: &str) -> bool {
        self.inside.reads(name) && !self.lost && self.answering(name).is_none() && !ignores(&self.inside, name, true)
    }

    /// Closes the element open at `at` and all after it. A browser opens the formatting elements among those again
    /// where it reads more, and closes a formatting element not open last by moving what is open after it, neither of
    /// which the sanitizer follows.
    fn close_through(&mut self, at: usize, formatting: bool) {
        if (formatting && self.inside.len() > at + 1) || self.inside.formatting.last().is_some_and(|last| *last > at) {
            self.lost = true;
        } else {
            self.inside.truncate(at);
        }
    }

    /// The form's own end tag.
    fn own_end(&mut self) -> Next {
        if self.inside.has_wall("template") {
            // In a <template> a browser closes the nested form in reach, with all it holds, and nothing else.
            if let Reach::Nested(again) = reach(&self.inside) {
                self.inside.truncate(again);
            }
            return Next::Step(Step::Within);
        }
        pop_implied(&mut self.inside, "");
        if self.inside.is_empty() && !self.lost {
            return Next::Step(Step::Ends);
        }
        // Something is left open in the form, which holds what follows: see `Form`.
        if !self.lost && self.inside.blocking.is_empty() {
            self.detached = true;
            return Next::Step(Step::Within);
        }
        // The end tag doesn't reach the form, or what is open in it is past telling.
        if self.depth == 0 { Next::Step(Step::Ends) } else { Next::Counted }
    }

    /// Where the last element named `name` open in the form is.
    fn last_open(&self, name: &str) -> Option<usize> {
        self.inside.last_named(name)
    }
}

/// Whether `tag` holds foreign content.
fn is_foreign(tag: &str) -> bool {
    matches!(tag, "svg" | "math")
}

/// Whether what is open last is an element of an `<svg>` or `<math>` in which a tag is theirs.
fn in_foreign(inside: &Opened) -> bool {
    matches!(inside.last(), Some(Inside::Wall("svg" | "math" | "annotation-xml") | Inside::Foreign))
}

/// Whether a browser's scope stops at what is open.
fn blocks(open: &Inside) -> bool {
    match open {
        Inside::Wall(wall) => SCOPE.contains(wall) || *wall == "select" || is_integration_point(wall),
        _ => false,
    }
}

/// A start tag of an `<svg>` or a `<math>`, or one in foreign content: whether it was one. `tag` is the dropped
/// element's own. One a browser breaks out of foreign content at is HTML's once it has.
fn open_foreign(tag: &str, inside: &mut Opened, name: &str, self_closing: bool, attrs: &[Attribute]) -> bool {
    if let Some(foreign) = ["svg", "math"].into_iter().find(|foreign| *foreign == name) {
        // A browser closes an <svg/> or <math/> at once.
        if !self_closing {
            inside.push(Inside::Wall(foreign));
        }
        return true;
    }
    if !in_foreign(inside) {
        return false;
    }
    if breaks_out(name, attrs) {
        return !leave_foreign(inside);
    }
    let within = match (inside.last_wall("svg"), inside.last_wall("math")) {
        (Some(svg), math) if math.is_none_or(|math| math < svg) => Some("svg"),
        (_, Some(_)) => Some("math"),
        _ => None,
    };
    let point = INTEGRATION_POINTS
        .iter()
        .filter(|(foreign, _)| Some(*foreign) == within)
        .find_map(|(_, points)| points.iter().find(|point| **point == name));
    if self_closing {
        return true;
    }
    if let Some(point) = point {
        inside.push(Inside::Wall(point));
    } else if name == tag {
        inside.push(Inside::Foreign);
    }
    true
}

/// An end tag in foreign content: a browser closes the element of that name open last, as long as it meets only
/// foreign elements on the way, and breaks out at a `</p>` or `</br>`. Whether it read the tag as foreign.
fn close_foreign(tag: &str, inside: &mut Opened, name: &str) -> bool {
    if matches!(name, "p" | "br") && in_foreign(inside) {
        return !leave_foreign(inside);
    }
    // Only an element of that name stops the reading back.
    if !(inside.has_wall(name) || (name == tag && inside.foreign > 0)) {
        return false;
    }
    for at in (0..inside.len()).rev() {
        let open = match &inside.items[at] {
            Inside::Wall(wall) if is_foreign(wall) || is_integration_point(wall) => *wall,
            Inside::Foreign => tag,
            _ => return false,
        };
        if open == name {
            inside.truncate(at);
            return true;
        }
    }
    false
}

/// Whether a browser breaks out of foreign content at the start tag `name` with `attrs`.
fn breaks_out(name: &str, attrs: &[Attribute]) -> bool {
    BREAKOUT.contains(&name)
        || (name == "font" && attrs.iter().any(|attr| matches!(&*attr.name.local, "color" | "face" | "size")))
}

/// Breaks out of foreign content, as a browser does at HTML in it: closes the `<svg>`s and `<math>`s open last, and
/// what is open in them, to an integration point or an HTML element. Whether the tag is HTML's now: in an
/// `<annotation-xml>`, which may be an integration point or not, the sanitizer stops, and reads the tag as foreign.
fn leave_foreign(inside: &mut Opened) -> bool {
    while matches!(inside.last(), Some(Inside::Wall("svg" | "math") | Inside::Foreign)) {
        inside.pop();
    }
    !in_foreign(inside)
}

/// Whether `wall` is one of the `INTEGRATION_POINTS`, which only foreign content holds.
fn is_integration_point(wall: &str) -> bool {
    INTEGRATION_POINTS.iter().any(|(_, points)| points.contains(&wall))
}

/// The end tag of a wall, which closes the last one of that name and all after it, but past no wall its scope stops
/// at. Whether `name` is one open.
fn close_wall(inside: &mut Opened, name: &str) -> bool {
    let Some(at) = inside.last_wall(name) else {
        return false;
    };
    let reached = match name {
        "template" => true,
        "table" => inside.last_wall("template").is_none_or(|template| template < at),
        _ => !inside.blocked_after(at),
    };
    if reached {
        inside.truncate(at);
    }
    true
}

/// A `<select>` or `<input>` in a dropped form or button: either closes the select open in reach and is ignored, and
/// a select with none opens one.
fn select_or_input(inside: &mut Opened, name: &str) {
    let open = inside.last_wall("select");
    match open.filter(|at| !inside.blocked_after(*at)) {
        Some(at) => inside.truncate(at),
        None if name == "select" => inside.push(Inside::Wall("select")),
        None => {}
    }
}

/// The elements a browser closes by itself at the end of what is open, but one named `except`.
fn pop_implied(inside: &mut Opened, except: &str) {
    while let Some(Inside::Open(open)) = inside.last() {
        if open == except || !IMPLIED.contains(&open.as_str()) {
            break;
        }
        inside.pop();
    }
}

/// Where a browser finds the dropped element's own tag, reading back from what is open last.
fn reach(inside: &Opened) -> Reach {
    // What is open as `Inside::Open` is neither.
    for at in inside.closed.iter().rev() {
        let open = &inside.items[*at];
        if *open == Inside::Again {
            return Reach::Nested(*at);
        }
        if blocks(open) {
            return Reach::Blocked;
        }
    }
    Reach::Root
}

/// A start tag read in a dropped button or select.
fn control_start(tag: &str, inside: &mut Opened, name: &str, self_closing: bool, attrs: &[Attribute]) -> Step {
    if open_foreign(tag, inside, name, self_closing, attrs) {
        return Step::Within;
    }
    if tag == "button" && matches!(name, "select" | "input") {
        select_or_input(inside, name);
        return Step::Within;
    }
    if let Some(wall) = SCOPE.iter().find(|wall| **wall == name) {
        inside.push(Inside::Wall(wall));
        return Step::Within;
    }
    if name == tag {
        match (tag, reach(inside)) {
            // A button closes the button in reach, and opens another in its place.
            ("button", Reach::Root) => inside.retain(|open| !matches!(open, Inside::Open(_))),
            ("button", Reach::Nested(_)) => {}
            // A select closes the select in reach, and is ignored.
            (_, Reach::Root) => return Step::Ends,
            (_, Reach::Nested(again)) => inside.truncate(again),
            (_, Reach::Blocked) => inside.push(Inside::Again),
        }
        return Step::Within;
    }
    // An <input> closes the select in reach too, and is read after it.
    if tag == "select" && name == "input" {
        match reach(inside) {
            Reach::Root => return Step::EndsBefore,
            Reach::Nested(again) => inside.truncate(again),
            Reach::Blocked => {}
        }
    }
    if tag == "button" && all_open(inside) && !OPENS_NOTHING.contains(&name) {
        inside.push(Inside::Open(name.to_owned()));
    }
    Step::Within
}

/// An end tag read in a dropped button or select.
fn control_end(tag: &str, inside: &mut Opened, name: &str) -> Step {
    if close_foreign(tag, inside, name) {
        return Step::Within;
    }
    if name == tag {
        // A browser closes the one in reach with all it holds, and ignores an end tag a wall stands before.
        match reach(inside) {
            Reach::Root => return Step::Ends,
            Reach::Nested(again) => inside.truncate(again),
            Reach::Blocked => {}
        }
        return Step::Within;
    }
    if !close_wall(inside, name)
        && inside.reads(name)
        && let Some(at) = answering(inside, name)
    {
        inside.truncate(at);
    }
    Step::Within
}

/// Whether a browser ignores the end tag `name` that nothing open in a dropped form or button answers. No `<p>` in
/// reach of one stands among their ancestors (a form's start tag closes it, and a button stops it), and `</body>` and
/// `</html>` close nothing. A `</li>` doesn't reach past a list, and an end tag that doesn't reach past a special
/// element (`reaches_past_special`) doesn't reach past one open in it, nor past the form or button itself where it
/// is still open (`special`).
fn ignores(inside: &Opened, name: &str, special: bool) -> bool {
    matches!(name, "p" | "body" | "html" | "br")
        || (name == "li" && !inside.lists.is_empty())
        || (!reaches_past_special(name) && (special || !inside.special.is_empty()))
}

/// Whether an end tag `name` may reach past a special element to what it names: a body closes a special element but
/// those of `ANY_OTHER`, an `<applet>`, `<object>` or `<marquee>`, by its scope, a formatting element by its own
/// algorithm, and a `<template>` wherever it is.
fn reaches_past_special(name: &str) -> bool {
    FORMATTING.contains(&name)
        || matches!(name, "applet" | "object" | "marquee" | "template")
        || (SPECIAL.contains(&name) && !ANY_OTHER.contains(&name))
}

/// Whether every element open in a dropped form or button is one it follows the elements of, with no wall in it.
fn all_open(inside: &Opened) -> bool {
    inside.closed.is_empty()
}

/// Where the element open in a dropped form or button that the end tag `name` answers is: one of its name, or for a
/// heading's, any heading.
fn answering(inside: &Opened, name: &str) -> Option<usize> {
    if HEADINGS.contains(&name) { inside.headings.last().copied() } else { inside.last_named(name) }
}
