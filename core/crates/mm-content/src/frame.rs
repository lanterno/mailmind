//! A mail body as the document its frame loads, and an attachment's image, or a PDF's first pages drawn, as the
//! document its preview loads.
//!
//! The frame's look is its parent's to give, so this holds no style. `<base target="_blank">` is there for a click
//! the parent hasn't caught yet: a sandbox with no popups stops a new tab, so the frame stays on the message.
//!
//! HTML given to `of_html` must have been through the sanitizer.

use std::sync::LazyLock;

use regex::Regex;

use crate::pdf::Pages;

/// Text as HTML shows it, and safe in an attribute: `&`, `<`, `>` and both quotes escaped.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            c => out.push(c),
        }
    }
    out
}

/// Standard base64, padded (RFC 4648).
pub fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], chunk.get(1).copied().unwrap_or(0), chunk.get(2).copied().unwrap_or(0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[((n >> shift) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn document(inner: &str) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><base target=\"_blank\"></head>\
         <body>{inner}</body></html>"
    )
}

/// Sanitized HTML as its frame's document.
pub fn of_html(safe_html: Option<&str>) -> String {
    document(safe_html.unwrap_or_default())
}

/// Plain text, whole and escaped. Folding a quote away is the parent's, which knows how.
pub fn of_text(text: Option<&str>) -> String {
    let text = text.filter(|t| !t.is_empty()).unwrap_or("(no content)");
    document(&format!("<pre>{}</pre>", escape(text)))
}

/// How much of a body's start `is_designed` reads, in bytes: a layout shows itself there.
const DESIGN_READ: usize = 65_536;

/// A tag: its name, and what follows it to its `>`. In sanitized HTML a `<` in the text is `&lt;`, so this is a tag.
static TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<([a-z][a-z0-9]*)\b([^>]*)>").expect("a pattern written in this crate compiles"));
/// What a style sheet holds, to its end tag or the end of what is read.
static STYLE_SHEET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)<style\b[^>]*>(.*?)(?:</style|\z)").expect("a pattern written in this crate compiles")
});
/// A rule's declarations in a style sheet: what its innermost braces hold.
static DECLARATIONS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{([^{}]*)\}").expect("a pattern written in this crate compiles"));
/// A width a tag is given, as an attribute or in its style: `width`, never `max-width` or `min-width`.
static WIDTH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?:^|[\s;"'])width\s*[=:]"#).expect("a pattern written in this crate compiles"));
/// A background a tag is given: `bgcolor`, or `background` or `background-color` in its style.
static BACKGROUND: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:^|[\s;"'])(?:bgcolor\s*=|background(?:-color)?\s*:)"#)
        .expect("a pattern written in this crate compiles")
});

/// The elements whose background is a layout's: a box, a table and its parts. A background on a word or a phrase (a
/// span, a mark, a font) is a letter's highlight.
const BOXES: &[&str] = &[
    "body", "table", "thead", "tbody", "tfoot", "tr", "td", "th", "div", "center", "section", "header", "footer",
    "article", "aside", "main", "nav",
];

/// What a letter's style sheet sets, as Outlook's and Word's do: its type, its colours, its margins and its page.
/// A sheet that sets anything else (a padding, a width, a background, a border) lays the mail out.
fn sets_a_letters_type(property: &str) -> bool {
    ["font", "mso-", "margin", "text-", "panose", "list-style"].iter().any(|start| property.starts_with(start))
        || matches!(
            property,
            "color"
                | "line-height"
                | "page"
                | "size"
                | "src"
                | "word-wrap"
                | "overflow-wrap"
                | "white-space"
                | "vertical-align"
                | "letter-spacing"
                | "unicode-range"
        )
}

/// Whether a style sheet does more than set a letter's type.
fn lays_out(sheet: &str) -> bool {
    DECLARATIONS.captures_iter(sheet).any(|rule| {
        rule[1].split(';').filter_map(|declaration| declaration.split_once(':')).any(|(property, _)| {
            let property = property.trim();
            !property.is_empty() && !sets_a_letters_type(property)
        })
    })
}

/// Whether sanitized HTML was laid out by its sender, not written: it has a style sheet that does more than set its
/// type, a box or a table with a background of its own, a table with a width, or a `<center>`. Such a mail (a receipt,
/// a newsletter) expects a white page and a browser's defaults, and every shell shows it on a sheet of its own, in its
/// own colours and type; a letter (a reply typed in a mail app, Outlook's with its style sheet of fonts and margins, a
/// highlighted phrase, a signature held to a `max-width`) has none of these and reads as prose. Only tags are read,
/// never the text, and only the start, where a layout shows itself.
pub fn is_designed(safe_html: &str) -> bool {
    let mut end = safe_html.len().min(DESIGN_READ);
    while !safe_html.is_char_boundary(end) {
        end -= 1;
    }
    let start = safe_html[..end].to_ascii_lowercase();
    STYLE_SHEET.captures_iter(&start).any(|sheet| lays_out(&sheet[1]))
        || TAG.captures_iter(&start).any(|tag| {
            let (name, rest) = (&tag[1], &tag[2]);
            name == "center"
                || (name == "table" && WIDTH.is_match(rest))
                || (BOXES.contains(&name) && BACKGROUND.is_match(rest))
        })
}

/// Which of the four kinds of image a preview shows these bytes are, by how they begin and never by what the
/// sender called them. An SVG is none of them: it is a document, and can hold a script.
pub fn image_type(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if data.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if data.get(..4) == Some(b"RIFF") && data.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

/// One image and nothing else, as large as fits its frame. `media_type` is `image_type`'s. The bytes are in the
/// document, since the policy on it fetches nothing.
pub fn of_image(data: &[u8], media_type: &str) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><style>html,body{{height:100%;margin:0}}\
         body{{display:flex;align-items:center;justify-content:center}}img{{max-width:100%;max-height:100%}}</style>\
         </head><body><img alt=\"\" src=\"data:{media_type};base64,{}\"></body></html>",
        base64(data)
    )
}

/// A PDF's first pages drawn (`pdf::render`), one under the other at the frame's width, and a line saying how many
/// more the download holds. The pictures are PNGs this server drew, and in the document, as an image's are.
pub fn of_pages(pages: &Pages) -> String {
    let mut inner = String::new();
    for (n, picture) in pages.pictures.iter().enumerate() {
        inner.push_str(&format!("<img alt=\"Page {}\" src=\"data:image/png;base64,{}\">", n + 1, base64(picture)));
    }
    let shown = pages.pictures.len();
    if pages.count > shown {
        let which = if shown == 1 { "Page 1".to_owned() } else { format!("Pages 1\u{2013}{shown}") };
        inner.push_str(&format!("<p>{which} of {}. Download it to see the rest.</p>", pages.count));
    }
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><style>html{{background:#ececec}}\
         body{{margin:0;padding:10px;display:flex;flex-direction:column;align-items:center;gap:10px}}\
         img{{display:block;max-width:100%;height:auto;background:#fff;box-shadow:0 1px 3px rgba(0,0,0,.3)}}\
         p{{margin:0;font:13px system-ui,sans-serif;color:#555}}</style></head><body>{inner}</body></html>"
    )
}
