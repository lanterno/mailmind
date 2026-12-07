//! The HTML sanitizer: a message's HTML read as a browser reads it, by html5ever's tokenizer, and written again from
//! an allowlist.
//!
//! The output is safe whatever the input, by construction: only `Writer` writes, and it writes a tag only as an
//! `Allowed` (a name from `ALLOWED`), an attribute only by a name from `GLOBAL_ATTRS` or `own_attrs`, every attribute
//! value escaped and double-quoted, every text escaped, and the fold's two fixed strings. The one raw text it writes
//! is a `<style>` body from the CSS sanitizer, and it writes that with every `<` taken out, so it can't end its
//! element. What the allowlist keeps of an attribute's value (no handler, no scheme but those `SAFE_URL` names) is
//! decided in `Sanitizer::attributes`.
//!
//! The tokenizer reads a tag's name and attributes, character references and comments as a browser does, and the
//! sink switches its state on a start tag as a browser's tree builder does with scripting off (the frame runs none):
//! see `raw_state`. What it does with each token is the sanitizer's own: keep, drop, unwrap (drop the tag, keep its
//! text), drop with all it holds, fold the quoted reply, count what it blocked. Where a browser's tree
//! builder would do more (close a `<p>`, move a table's text), the sanitizer doesn't: it leaves unclosed what the
//! message left unclosed, for the browser to close. It follows the builder only to tell where a dropped element ends
//! (`dropped`): at its end tag, or where a browser ends it when the text after it would otherwise be lost. A dropped
//! `<head>`'s style sheets are kept, as a browser applies them, and what a browser shows of a `<noscript>`, an
//! `<applet>`, an `<object>`'s fallback and an `<xml>` left unclosed is unwrapped, through the same allowlist.

use std::borrow::Cow;
use std::cell::RefCell;
use std::panic;
use std::sync::LazyLock;

use html5ever::Attribute;
use html5ever::tendril::StrTendril;
use html5ever::tokenizer::states::RawKind;
use html5ever::tokenizer::{BufferQueue, Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts};
use regex::Regex;

use super::css::{self, CssContext, DATA_IMAGE, SAFE_URL};
use super::dropped::{Dropped, Step};
use super::outside::{Outside, TABLE_ENDS, TABLE_STARTS};
use super::text::{self, pattern, space};

/// Tags dropped with all they hold, to where `Dropped` ends each, but a `<head>`'s `<style>` sheets, which are kept,
/// and what a browser shows of a `<noscript>`, an `<applet>`, an `<object>` and an `<xml>` (see `Sanitizer::open`). A
/// browser shows none of what a `<noembed>` or `<noframes>` holds, as it does none of a `<script>`'s.
const DROP_WITH_CONTENT: &[&str] = &[
    "script", "head", "title", "iframe", "object", "applet", "form", "button", "select", "textarea", "noscript",
    "template", "svg", "math", "frameset", "xml", "noembed", "noframes",
];

/// Tags dropped that hold nothing, so they never start a skip that would swallow the rest of the message.
const DROP_VOID: &[&str] = &["meta", "link", "base", "input", "frame", "source", "param", "keygen", "embed"];

/// The characters a browser reads as space in a `<head>`.
const HTML_SPACE: [char; 5] = ['\t', '\n', '\x0C', '\r', ' '];

/// The tags written. Any other is unwrapped: the tag goes, its text stays.
#[rustfmt::skip]
const ALLOWED: &[&str] = &[
    "p", "br", "hr", "div", "span", "a", "b", "i", "u", "s", "strike", "em", "strong", "small", "sub", "sup", "mark",
    "abbr", "cite", "q", "blockquote", "pre", "code", "kbd", "samp", "var", "ul", "ol", "li", "dl", "dt", "dd",
    "table", "thead", "tbody", "tfoot", "tr", "td", "th", "caption", "colgroup", "col", "h1", "h2", "h3", "h4", "h5",
    "h6", "img", "figure", "figcaption", "center", "font", "address", "article", "section", "header", "footer",
    "main", "nav", "aside", "wbr", "time", "details", "summary",
];

/// The written tags that have no end tag, written `<br/>`.
const VOID: &[&str] = &["br", "hr", "img", "col", "wbr"];

/// The attributes kept on every written tag, besides a sanitized `style`.
const GLOBAL_ATTRS: &[&str] =
    &["dir", "title", "lang", "align", "colspan", "rowspan", "width", "height", "valign", "span", "start", "datetime"];

/// The attributes kept on one tag besides the global ones. A mail laid out in tables says its colours and spacing
/// in the table's own attributes and its type in `<font>`'s, as mail apps that read no style sheet need it to: a
/// dark band's `bgcolor` under white text, `cellpadding` and `cellspacing` of none, a `border` of none round a
/// linked image. Each is a plain value that names nothing to load.
fn own_attrs(tag: &str) -> &'static [&'static str] {
    match tag {
        "a" => &["href"],
        "img" => &["src", "alt", "border"],
        "table" => &["bgcolor", "border", "cellpadding", "cellspacing"],
        "thead" | "tbody" | "tfoot" | "tr" => &["bgcolor"],
        "td" | "th" => &["colspan", "rowspan", "bgcolor"],
        "font" => &["color", "face", "size"],
        _ => &[],
    }
}

/// Attributes dropped whatever tag they stand on, besides every `on*` handler: each loads or acts on something.
const DROPPED_ATTRS: &[&str] = &["srcset", "background", "formaction", "xlink:href"];

/// A `style` attribute longer than this, in characters, is dropped. The CSS sanitizer keeps nothing of one past
/// `css::INLINE_MAX` either.
const STYLE_ATTR_MAX: usize = 8192;
/// Any other attribute whose value is longer than this, in characters, is dropped.
const ATTR_VALUE_MAX: usize = 2048;

/// What drops a plain attribute's value: CSS or script smuggled into `color=` or `width=`. Matched on
/// `text::i_folded`.
static BAD_ATTR_VALUE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(concat!(
        r"(?i)expression",
        space!(),
        r"*\(|javascript",
        space!(),
        r"*:|vbscript",
        space!(),
        r"*:|behaviou?r",
        space!(),
        r"*:|-moz-binding|@import|&",
        space!(),
        r"*\{|/\*",
    ))
});

/// The fold's opening: the first quoted reply of a message with something before it, and all after it, go behind a
/// toggle the reader's stylesheet draws.
pub const FOLD_OPEN: &str = "<details class=\"mm-quote\"><summary>\u{b7}\u{b7}\u{b7} quoted text</summary>";
/// The fold's close, at the very end of what `sanitize` writes.
pub const FOLD_CLOSE: &str = "</details>";

/// What the sanitizer blocked of a message, for the reader to offer to load.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Blocked {
    /// Remote and data images left out while images are blocked.
    pub images: usize,
    /// Links whose URL had a scheme the sanitizer doesn't keep.
    pub links: usize,
    /// CSS declarations dropped for a remote url() while images are blocked.
    pub css_urls: usize,
}

/// A message's HTML made safe to show, and what was blocked of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sanitized {
    pub html: String,
    pub blocked: Blocked,
}

/// `html`, sanitized. `load_images` keeps remote images and CSS backgrounds; `fold` is for reading, and puts a quoted
/// reply behind a toggle, which mail going out must not carry.
pub fn sanitize(html: &str, load_images: bool, fold: bool) -> Sanitized {
    // html5ever asserts its own invariants as it reads. Were one ever to fail, the reader still gets the text, all of
    // it escaped.
    panic::catch_unwind(|| {
        let sink = tokenize(html, Sink(RefCell::new(Sanitizer::new(load_images, fold))));
        sink.0.into_inner().finish()
    })
    .unwrap_or_else(|_| {
        let mut out = Writer::default();
        out.text(html);
        Sanitized { html: out.0, blocked: Blocked::default() }
    })
}

/// `html`, sanitized before replies stopped carrying the fold, without it: a draft's stored quote. `sanitize` closes
/// the fold at the very end of what it writes, so the last close is the fold's.
pub fn without_fold(html: &str) -> String {
    let Some(open) = html.find(FOLD_OPEN) else { return html.to_owned() };
    let (head, rest) = (&html[..open], &html[open + FOLD_OPEN.len()..]);
    match rest.rfind(FOLD_CLOSE) {
        Some(close) => [head, &rest[..close], &rest[close + FOLD_CLOSE.len()..]].concat(),
        None => [head, rest].concat(),
    }
}

/// A token of HTML as `read` gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Read {
    /// A start tag: its name and its attributes, in order, as a browser reads them.
    Start { name: String, attrs: Vec<(String, String)>, self_closing: bool },
    /// An end tag's name.
    End { name: String },
    /// Text, its character references decoded.
    Text(String),
    /// A comment's text.
    Comment(String),
}

/// What a browser's tokenizer reads of `html`, token by token, its state switched on start tags as `sanitize`
/// switches it outside `<svg>` and `<math>`. It is for reading back what `sanitize` wrote, which holds neither.
pub fn read(html: &str) -> Vec<Read> {
    tokenize(html, Recorder::default()).0.into_inner()
}

/// The state a browser's tree builder puts the tokenizer in after a start tag, with scripting off: the text of a
/// `<title>` or `<textarea>` is RCDATA (character references, no tags), of `<style>`, `<xmp>`, `<iframe>`,
/// `<noembed>` and `<noframes>` RAWTEXT, of `<script>` script data, and all after `<plaintext>` is text. A
/// `<noscript>` holds markup, as scripting is off.
fn raw_state(tag: &str) -> TokenSinkResult<()> {
    match tag {
        "title" | "textarea" => TokenSinkResult::RawData(RawKind::Rcdata),
        "style" | "xmp" | "iframe" | "noembed" | "noframes" => TokenSinkResult::RawData(RawKind::Rawtext),
        "script" => TokenSinkResult::RawData(RawKind::ScriptData),
        "plaintext" => TokenSinkResult::Plaintext,
        _ => TokenSinkResult::Continue,
    }
}

/// Runs html5ever's tokenizer over `html` into `sink`, to the end, and gives the sink back.
fn tokenize<S: TokenSink<Handle = ()>>(html: &str, sink: S) -> S {
    let input = BufferQueue::default();
    input.push_back(StrTendril::from_slice(html));
    // The input is text already decoded, so a byte order mark at its start is a character like any other.
    let tokenizer = Tokenizer::new(sink, TokenizerOpts { discard_bom: false, ..TokenizerOpts::default() });
    // A sink here never asks the tokenizer to stop for a script, so one feed reads all of it.
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    tokenizer.sink
}

/// A tag the allowlist names: the only kind `Writer` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Allowed(&'static str);

impl Allowed {
    fn named(name: &str) -> Option<Self> {
        ALLOWED.iter().copied().find(|allowed| *allowed == name).map(Allowed)
    }

    fn is_void(self) -> bool {
        VOID.contains(&self.0)
    }

    /// The name of an attribute this tag keeps, as the allowlist writes it.
    fn attribute(self, name: &str) -> Option<&'static str> {
        GLOBAL_ATTRS.iter().chain(own_attrs(self.0)).find(|allowed| **allowed == name).copied()
    }

    /// The attribute of this tag that holds a URL.
    fn url_attribute(self) -> Option<&'static str> {
        match self.0 {
            "a" => Some("href"),
            "img" => Some("src"),
            _ => None,
        }
    }
}

/// What the sanitizer writes, and all it can write: allowlisted tags, attributes by allowlisted names with their
/// values escaped and double-quoted, escaped text, a style sheet with no `<` in it, and the fold.
#[derive(Debug, Default)]
struct Writer(String);

impl Writer {
    /// Text, its `&`, `<` and `>` escaped, and a carriage return written as the reference that named it: one written
    /// as itself reads back as a line feed, as every line break does.
    fn text(&mut self, text: &str) {
        for c in text.chars() {
            match c {
                '&' => self.0.push_str("&amp;"),
                '<' => self.0.push_str("&lt;"),
                '>' => self.0.push_str("&gt;"),
                '\r' => self.0.push_str("&#13;"),
                _ => self.0.push(c),
            }
        }
    }

    /// An attribute's value, its `&`, `<`, `>` and both quotes escaped, and a carriage return as in text.
    fn value(&mut self, value: &str) {
        for c in value.chars() {
            match c {
                '&' => self.0.push_str("&amp;"),
                '<' => self.0.push_str("&lt;"),
                '>' => self.0.push_str("&gt;"),
                '\r' => self.0.push_str("&#13;"),
                '"' => self.0.push_str("&quot;"),
                '\'' => self.0.push_str("&#x27;"),
                _ => self.0.push(c),
            }
        }
    }

    /// A start tag with its attributes in the order given. A void one closes itself: `<img/>`.
    fn open(&mut self, tag: Allowed, attrs: &[(&'static str, Cow<'_, str>)]) {
        self.0.push('<');
        self.0.push_str(tag.0);
        for (name, value) in attrs {
            self.0.push(' ');
            self.0.push_str(name);
            self.0.push_str("=\"");
            self.value(value);
            self.0.push('"');
        }
        self.0.push_str(if tag.is_void() { "/>" } else { ">" });
    }

    fn close(&mut self, tag: Allowed) {
        self.0.push_str("</");
        self.0.push_str(tag.0);
        self.0.push('>');
    }

    /// A `<style>` element holding `sheet`, which the CSS sanitizer wrote. Its text is raw, as a browser reads a style
    /// sheet's, so any `<` goes: without one nothing can end the element early.
    fn style_sheet(&mut self, sheet: &str) {
        self.0.push_str("<style>");
        self.0.extend(sheet.chars().filter(|c| *c != '<'));
        self.0.push_str("</style>");
    }

    fn fold_open(&mut self) {
        self.0.push_str(FOLD_OPEN);
    }

    fn fold_close(&mut self) {
        self.0.push_str(FOLD_CLOSE);
    }
}

/// What the sanitizer has read so far, and what it has written.
#[derive(Debug)]
struct Sanitizer {
    out: Writer,
    fold: bool,
    css: CssContext,
    blocked_images: usize,
    blocked_links: usize,
    /// The element being dropped with all it holds.
    dropped: Option<Dropped>,
    /// Whether the tokenizer is reading raw text, which only its end tag ends.
    raw: bool,
    /// How deep inside `<blockquote>`s.
    quote_depth: usize,
    /// Whether the fold has opened.
    folded: bool,
    /// Whether any text but whitespace came before the first quote: only then is there something to fold under.
    has_content: bool,
    /// The text of the `<style>` being read, which is written once its end tag comes.
    style: Option<String>,
    /// The `<xml>` being read. Its end tag drops what it holds: an Office document's settings, which show as stray
    /// words. One left unclosed holds the rest of the message, which a browser shows, so what it holds is read as any
    /// other and taken back if its end tag comes.
    xml: Option<Xml>,
    /// What a browser has open outside the element being dropped, as far as the sanitizer follows it.
    outside: Outside,
}

/// An `<xml>` being read, what it holds written as it comes.
#[derive(Debug)]
struct Xml {
    /// How deep the count of `<xml>` and `</xml>` stands.
    depth: usize,
    /// Where the sanitizer stood at its start tag, to go back to at its end tag.
    before: Before,
}

/// What the sanitizer has written and counted, at an `<xml>`'s start tag.
#[derive(Debug, Clone, Copy)]
struct Before {
    written: usize,
    css: CssContext,
    blocked_images: usize,
    blocked_links: usize,
    quote_depth: usize,
    folded: bool,
    has_content: bool,
}

impl Sanitizer {
    fn new(load_images: bool, fold: bool) -> Self {
        Self {
            out: Writer::default(),
            fold,
            css: CssContext::new(load_images),
            blocked_images: 0,
            blocked_links: 0,
            dropped: None,
            raw: false,
            quote_depth: 0,
            folded: false,
            has_content: false,
            style: None,
            xml: None,
            outside: Outside::default(),
        }
    }

    /// Where the sanitizer stands, to go back to.
    fn before(&self) -> Before {
        Before {
            written: self.out.0.len(),
            css: self.css,
            blocked_images: self.blocked_images,
            blocked_links: self.blocked_links,
            quote_depth: self.quote_depth,
            folded: self.folded,
            has_content: self.has_content,
        }
    }

    /// Goes back to where the sanitizer stood `before`: what it wrote since is taken back, and what it counted.
    fn go_back(&mut self, before: Before) {
        self.out.0.truncate(before.written);
        self.css = before.css;
        self.blocked_images = before.blocked_images;
        self.blocked_links = before.blocked_links;
        self.quote_depth = before.quote_depth;
        self.folded = before.folded;
        self.has_content = before.has_content;
        self.dropped = None;
        self.raw = false;
        self.style = None;
    }

    /// Whether the tokenizer is in foreign content, which a browser reads otherwise: no tag there switches it to raw
    /// text, a tag written to close itself does, and a CDATA section is one. All of it is dropped.
    fn in_foreign_content(&self) -> bool {
        self.dropped.as_ref().is_some_and(Dropped::foreign)
    }

    /// Whether a `<head>` outside any `<template>` in it is being dropped.
    fn in_bare_head(&self) -> bool {
        self.dropped.as_ref().is_some_and(Dropped::is_bare_head)
    }

    fn start(&mut self, tag: &Tag) -> TokenSinkResult<()> {
        // A browser reads a tag by what is open before it: an <svg> element's <title> is foreign, what it holds isn't.
        let foreign = self.dropped.as_ref().is_some_and(|dropped| dropped.foreign_start(&tag.name));
        // An <xml> in an <xml> counts, as any other dropped element's own tag does.
        if &*tag.name == "xml"
            && !(foreign && tag.self_closing)
            && let Some(xml) = &mut self.xml
        {
            xml.depth += 1;
        }
        self.open(tag);
        let state = if foreign { TokenSinkResult::Continue } else { raw_state(&tag.name) };
        self.raw = !matches!(state, TokenSinkResult::Continue);
        state
    }

    fn open(&mut self, tag: &Tag) {
        let name = &*tag.name;
        // A head's style sheet applies as one in the body does, so it is kept, sanitized as any other is. One in a
        // <template> applies to nothing.
        if name == "style" && self.in_bare_head() {
            self.style = Some(String::new());
            return;
        }
        if let Some(dropped) = &mut self.dropped {
            // A table's part closes the element in a table's cell, row or section, as it closes that.
            let step = if (TABLE_STARTS.contains(&name) || name == "table")
                && self.outside.in_a_table()
                && dropped.closed_by_table(name, true, self.outside.in_a_cell())
            {
                Step::EndsBefore
            } else {
                dropped.start(name, tag.self_closing, &tag.attrs)
            };
            match step {
                Step::Within => return,
                Step::Ends => {
                    self.dropped = None;
                    return;
                }
                Step::EndsBefore => self.dropped = None,
            }
        }
        // A browser ignores a form while one is open, and in a table outside a cell it opens one empty and closes it at
        // once: the rest is the table's.
        if name == "form" && (self.outside.form_starts() || self.outside.form_is_empty()) {
            return;
        }
        let unwrapped = match name {
            "noscript" | "applet" | "xml" => !hides(&tag.attrs),
            "object" => shows_fallback(&tag.attrs),
            _ => false,
        };
        // What a browser opens, but a dropped element, which `dropped` follows, and a style sheet, which only its end
        // tag closes.
        if name != "style" && (unwrapped || !DROP_WITH_CONTENT.contains(&name)) {
            self.outside.start(name);
        }
        if DROP_VOID.contains(&name) {
            return;
        }
        if name == "style" {
            self.style = Some(String::new());
            return;
        }
        // A browser shows what these hold where no attribute may hide it: a <noscript>'s, as the frame runs no
        // script, an <applet>'s, as a browser runs none and shows it as any element it doesn't know, an <object>'s
        // fallback, as the frame loads no object (see `shows_fallback`), and an <xml>'s, as any element's (see
        // `xml`).
        if unwrapped {
            if name == "xml" && self.xml.is_none() {
                self.xml = Some(Xml { depth: 1, before: self.before() });
            }
            return;
        }
        if let Some(dropped) = DROP_WITH_CONTENT.iter().find(|dropped| **dropped == name) {
            // A browser closes an <svg/> or <math/> at once. On any other HTML element it ignores the slash.
            if !(tag.self_closing && matches!(name, "svg" | "math")) {
                self.dropped = Some(Dropped::new(dropped, &tag.attrs));
            }
            return;
        }
        let Some(allowed) = Allowed::named(name) else { return };
        if allowed.0 == "blockquote" {
            // Replies put the quote last, so the first top-level quote and all after it fold, when something came
            // before it: a message that is all quote doesn't.
            if self.fold && self.quote_depth == 0 && !self.folded && self.has_content {
                self.out.fold_open();
                self.folded = true;
            }
            self.quote_depth += 1;
        }
        let attrs = self.attributes(allowed, &tag.attrs);
        self.out.open(allowed, &attrs);
    }

    fn end(&mut self, name: &str) {
        // In raw text the tokenizer reads no end tag but the one that ends it.
        self.raw = false;
        if name == "form" {
            self.outside.form_ends();
        }
        if name == "xml"
            && let Some(xml) = &mut self.xml
        {
            xml.depth -= 1;
            if xml.depth == 0 {
                let before = xml.before;
                self.xml = None;
                self.go_back(before);
                self.outside.end(name);
                return;
            }
        }
        if name == "style"
            && let Some(sheet) = self.style.take()
        {
            self.style_sheet(&sheet);
            return;
        }
        if let Some(dropped) = &mut self.dropped {
            // An end tag that reaches past the element, to one a browser has open outside it, closes it: a table's
            // part's, which only a table or template of the element's stops, and another where nothing open in the
            // element answers it.
            let closes_it = if TABLE_ENDS.contains(&name) {
                dropped.closed_by_table(name, false, true) && self.outside.reaches(name, false)
            } else {
                match dropped.passed_by(name) {
                    Some(special) if self.outside.reaches(name, special) => true,
                    // A formatting element's end tag past the special element being dropped moves what that holds.
                    Some(true) if self.outside.adopts(name) => {
                        dropped.adopted();
                        false
                    }
                    _ => false,
                }
            };
            let step = if closes_it { Step::EndsBefore } else { dropped.end(name) };
            match step {
                Step::Within => return,
                Step::Ends => {
                    self.dropped = None;
                    return;
                }
                Step::EndsBefore => self.dropped = None,
            }
        }
        self.outside.end(name);
        // A browser reads a </br> as a <br>.
        if name == "br" {
            self.out.open(Allowed("br"), &[]);
            return;
        }
        if let Some(allowed) = Allowed::named(name)
            && !allowed.is_void()
        {
            self.out.close(allowed);
            if allowed.0 == "blockquote" && self.quote_depth > 0 {
                self.quote_depth -= 1;
            }
        }
    }

    fn text(&mut self, data: &str) {
        if let Some(sheet) = &mut self.style {
            sheet.push_str(data);
            return;
        }
        let mut data = data;
        // Text that isn't space ends a head, past the space that leads it, and is read as the body's.
        if self.in_bare_head() && !self.raw {
            let body = data.trim_start_matches(HTML_SPACE);
            if !body.is_empty() {
                self.dropped = None;
                data = body;
            }
        }
        if self.dropped.is_some() {
            return;
        }
        if !text::strip(data).is_empty() && self.quote_depth == 0 && !self.folded {
            self.has_content = true;
        }
        self.out.text(data);
    }

    fn style_sheet(&mut self, css: &str) {
        let sheet = css::sanitize_css_stylesheet(css, &mut self.css);
        if !sheet.is_empty() {
            self.out.style_sheet(&sheet);
        }
    }

    /// The attributes an allowed tag keeps, in the order given, by their allowlisted names: a sanitized `style`, a URL
    /// with a kept scheme, and plain values with nothing smuggled in. A link that keeps its `href` opens apart from
    /// the reader, telling the page it leaves nothing.
    fn attributes<'a>(&mut self, tag: Allowed, attrs: &'a [Attribute]) -> Vec<(&'static str, Cow<'a, str>)> {
        let mut kept = Vec::new();
        for attr in attrs {
            let (name, value) = (&*attr.name.local, &*attr.value);
            if name == "style" {
                if text::length(value) <= STYLE_ATTR_MAX {
                    let style = css::sanitize_inline_style(value, &mut self.css);
                    if !style.is_empty() {
                        kept.push(("style", Cow::Owned(style)));
                    }
                }
                continue;
            }
            if name.starts_with("on") || DROPPED_ATTRS.contains(&name) {
                continue;
            }
            let Some(name) = tag.attribute(name) else { continue };
            if tag.url_attribute() == Some(name) {
                let url = if name == "src" { self.image_source(value) } else { self.link(value) };
                if let Some(url) = url {
                    kept.push((name, Cow::Borrowed(url)));
                }
                continue;
            }
            if text::length(value) > ATTR_VALUE_MAX || BAD_ATTR_VALUE.is_match(&text::i_folded(value)) {
                continue;
            }
            kept.push((name, Cow::Borrowed(value)));
        }
        if tag.0 == "a" && kept.iter().any(|(name, _)| *name == "href") {
            kept.push(("rel", Cow::Borrowed("noopener noreferrer nofollow")));
            kept.push(("target", Cow::Borrowed("_blank")));
        }
        kept
    }

    /// An image's `src` kept, or None. A raster data image, and a remote or `cid:` one, only while images load; each
    /// left out then counts as blocked.
    fn image_source<'a>(&mut self, value: &'a str) -> Option<&'a str> {
        if !value.is_empty() && DATA_IMAGE.is_match(&text::i_folded(value)) {
            if !self.css.load_images {
                self.blocked_images += 1;
                return None;
            }
            return Some(value);
        }
        // How the source starts once it is lower-cased. Lower-casing makes no space, and each character gives at
        // least one, so the first four past the spaces say as much as the whole.
        let start = text::lower(text::prefix(value.trim_start_matches(text::is_space), 4));
        let safe = if start.starts_with("http") || start.starts_with("cid") { safe_url(value) } else { None };
        if safe.is_some() && !self.css.load_images {
            self.blocked_images += 1;
            return None;
        }
        safe
    }

    /// A link's `href` kept, or None, which counts as a blocked link.
    fn link<'a>(&mut self, value: &'a str) -> Option<&'a str> {
        let safe = safe_url(value);
        if safe.is_none() {
            self.blocked_links += 1;
        }
        safe
    }

    fn finish(mut self) -> Sanitized {
        // A <style> never closed is written at the end, so the rest of the message isn't lost with it.
        if let Some(sheet) = self.style.take()
            && !sheet.is_empty()
        {
            self.style_sheet(&sheet);
        }
        if self.folded {
            self.out.fold_close();
        }
        Sanitized {
            html: self.out.0,
            blocked: Blocked {
                images: self.blocked_images,
                links: self.blocked_links,
                css_urls: self.css.blocked_urls,
            },
        }
    }
}

/// Whether an element's attributes may hide what it holds: a `hidden`, or a `style`, which the element unwrapped
/// loses. Such an element stays dropped with all it holds.
fn hides(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| matches!(&*attr.name.local, "hidden" | "style"))
}

/// The types Chromium shows an `<object>` as an image of, which it shows in the object's place.
#[rustfmt::skip]
const IMAGE_TYPES: &[&str] = &[
    "image/apng", "image/avif", "image/bmp", "image/gif", "image/jpeg", "image/jpg", "image/jxl", "image/pjpeg",
    "image/png", "image/vnd.microsoft.icon", "image/webp", "image/x-icon", "image/x-png", "image/x-xbitmap",
];

/// Whether a browser shows an `<object>`'s fallback in the mail frame, whose policy loads no object, an image's
/// included: it shows the fallback wherever its `data` names something to load, whatever its scheme. It doesn't where
/// the object is a frame of its own, an `about:` page, nor where it names nothing to load and its type is one of the
/// `IMAGE_TYPES`: an image of nothing stands in its place. The sanitizer keeps it dropped, too, at the document's own
/// address with a fragment, which Chromium was once seen to load as a frame.
fn shows_fallback(attrs: &[Attribute]) -> bool {
    let value = |name: &str| attrs.iter().find(|attr| &*attr.name.local == name).map(|attr| &*attr.value);
    if hides(attrs) {
        return false;
    }
    // Chromium reads the type up to any parameter, its case ignored and no space trimmed.
    let image = value("type").is_some_and(|kind| {
        let kind = kind.split(';').next().unwrap_or_default();
        IMAGE_TYPES.iter().any(|image| kind.eq_ignore_ascii_case(image))
    });
    // A browser reads a URL past the controls and spaces around it, and without its tabs and line breaks.
    let data: String = value("data")
        .unwrap_or_default()
        .trim_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    if data.is_empty() {
        return !image;
    }
    if image {
        return true;
    }
    let scheme = data.split_once(':').map(|(scheme, _)| scheme).filter(|scheme| {
        let mut chars = scheme.chars();
        chars.next().is_some_and(|c| c.is_ascii_alphabetic())
            && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    });
    match scheme {
        Some(scheme) => !scheme.eq_ignore_ascii_case("about"),
        None => !data.starts_with('#'),
    }
}

/// `value` if its scheme is one kept, read past the controls and spaces that could hide another (`java\tscript:`).
fn safe_url(value: &str) -> Option<&str> {
    if value.is_empty() {
        return None;
    }
    let bare: String = value.chars().filter(|c| !text::is_control(*c)).collect();
    SAFE_URL.is_match(&text::i_folded(&bare)).then_some(value)
}

/// The sanitizer as html5ever's sink. The tokenizer hands it tokens through a shared reference.
struct Sink(RefCell<Sanitizer>);

impl TokenSink for Sink {
    type Handle = ();

    fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
        let mut sanitizer = self.0.borrow_mut();
        match token {
            Token::TagToken(tag) if tag.kind == TagKind::StartTag => return sanitizer.start(&tag),
            Token::TagToken(tag) => sanitizer.end(&tag.name),
            Token::CharacterTokens(data) => sanitizer.text(&data),
            // A browser drops a NUL in text. The tokenizer has already made one U+FFFD everywhere else.
            Token::NullCharacterToken => {}
            // Comments, doctypes and parse errors show nothing.
            Token::CommentToken(_) | Token::DoctypeToken(_) | Token::ParseError(_) | Token::EOFToken => {}
        }
        TokenSinkResult::Continue
    }

    fn adjusted_current_node_present_but_not_in_html_namespace(&self) -> bool {
        self.0.borrow().in_foreign_content()
    }
}

/// A sink that records what it reads, for `read`.
#[derive(Default)]
struct Recorder(RefCell<Vec<Read>>);

impl TokenSink for Recorder {
    type Handle = ();

    fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
        let mut read = self.0.borrow_mut();
        match token {
            Token::TagToken(tag) if tag.kind == TagKind::StartTag => {
                let attrs = tag.attrs.iter().map(|a| (a.name.local.to_string(), a.value.to_string())).collect();
                read.push(Read::Start { name: tag.name.to_string(), attrs, self_closing: tag.self_closing });
                return raw_state(&tag.name);
            }
            Token::TagToken(tag) => read.push(Read::End { name: tag.name.to_string() }),
            Token::CharacterTokens(data) => match read.last_mut() {
                Some(Read::Text(text)) => text.push_str(&data),
                _ => read.push(Read::Text(data.to_string())),
            },
            Token::NullCharacterToken => {}
            Token::CommentToken(data) => read.push(Read::Comment(data.to_string())),
            Token::DoctypeToken(_) | Token::ParseError(_) | Token::EOFToken => {}
        }
        TokenSinkResult::Continue
    }
}
