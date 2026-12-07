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

/// A table given a width, by an attribute or a style.
static WIDE_TABLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<table[^>]*\bwidth").expect("a pattern written in this crate compiles"));

/// Whether sanitized HTML was laid out by its sender, not written: it has a style sheet, a background of its own, or a
/// table with a width. Such a mail (a receipt, a newsletter) expects a white page and a browser's defaults, and every
/// shell shows it on a sheet of its own, in its own colours and type; a letter (a reply typed in a mail app) has none
/// of these and reads as prose. Only the start is read, where a layout shows itself.
pub fn is_designed(safe_html: &str) -> bool {
    let mut end = safe_html.len().min(DESIGN_READ);
    while !safe_html.is_char_boundary(end) {
        end -= 1;
    }
    let start = safe_html[..end].to_ascii_lowercase();
    ["<style", "bgcolor=", "background-color", "background:", "<center"].iter().any(|mark| start.contains(mark))
        || WIDE_TABLE.is_match(&start)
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
