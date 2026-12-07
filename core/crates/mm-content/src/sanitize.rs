//! A message's HTML, made safe to show: an allowlist over the tokens a browser would read, every value escaped.
//!
//! This is defence in depth. The boundary is the reader's frame, sandboxed with a deny-all policy, so a miss here
//! alone runs no script (docs/security.md). The sanitizer is the backstop behind it: it writes the message again from
//! an allowlist, and leaves out scripts, handlers, schemes it doesn't keep, embedded objects and, unless the person
//! asks for them, remote images, which would tell a sender the message was opened.
//!
//! `html` is the HTML sanitizer and `css` the CSS one under it, for `style` attributes and `<style>` sheets. The HTML
//! is read as a browser reads it, and where a rule here and a browser's reading part, the browser's reading wins.
//!
//! Where the reader shows a message other than a browser would, on purpose:
//!
//! - **A closed `<xml>`'s text** is dropped. It holds an Office document's settings, which a browser shows as stray
//!   words at the top of the message. One left open holds the rest of the message, which is shown.
//! - **A `<video>`'s or `<audio>`'s fallback** shows where a browser shows a player. The frame loads no media, so the
//!   player would stay empty, and the fallback is what the sender wrote for a reader that plays none.
//! - **`class` and `id`** are kept on no element, so a sheet's rule that names one matches nothing, and the message
//!   shows as that rule's element would unstyled. The frame styles its own parts by class (the quote fold's
//!   `mm-quote`, dark mode's `mm-dark` on the body), which a message's own classes and sheets would otherwise reach.
//! - **Where a dropped element ends** follows a browser's tree builder only as far as the `dropped` and `outside`
//!   modules do: past that it keeps to the end tag that ends the element by the count. HTML in an `<svg>`'s or
//!   `<math>`'s element that holds it (`foreignObject`, `desc`, `title`, `mi` and the like) is read that way. The
//!   reader may show more there than a browser, which keeps such HTML open past the `<svg>`'s end tag, but it may also
//!   show less: where that HTML's end tag closes an `<svg>` opened in it, the count never comes back down, and the rest
//!   of the message is lost (`<svg><foreignObject><div><svg></div></foreignObject></svg>after` shows nothing, Chromium
//!   `after`). Following that HTML is still to do (ROADMAP, #37).

pub mod css;
mod dropped;
pub mod html;
mod outside;
mod text;

pub use css::{CssContext, sanitize_css_stylesheet, sanitize_inline_style};
pub use html::{Blocked, FOLD_CLOSE, FOLD_OPEN, Read, Sanitized, read, sanitize, without_fold};
