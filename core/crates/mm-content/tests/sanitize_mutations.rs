//! The sanitizer against mutation XSS (test-strategy.md section 6, "The sanitizer removes everything active"): markup
//! a browser's tree builder moves, closes or reopens, so that what was text or an attribute becomes an element. Three
//! things the Python app's tests/security/test_sanitize_in_browsers.py held, which tests/sanitize.rs doesn't:
//!
//! - the mutation classics it has no case for: an `<isindex>`, a `<video>`'s `<source>`, a handler on `<html>`, a
//!   `srcset` naming a script, HTML nested through `<math>` and `<svg>`, an empty comment, and a `<style>` in a
//!   `<select>`;
//! - the fixed point: the sanitizer's output is its own sanitizing, so sanitizing again moves nothing;
//! - a run of inputs drawn from a fixed seed out of the pieces the attacks are made of, so a failure is the same on
//!   every run and names its input.
//!
//! Every output is read back as a browser reads it and held to the allowlist, as tests/sanitize.rs holds its own. A
//! browser's own parser reads the same outputs in tests/e2e/browser/test_sanitize_in_chromium.py.

use mm_content::sanitize::{Blocked, Read, read, sanitize, without_fold};

/// The tags the sanitizer may write: its allowlist, and the `<style>` holding a sanitized sheet (tests/sanitize.rs's
/// `WRITTEN`).
#[rustfmt::skip]
const WRITTEN: &[&str] = &[
    "p", "br", "hr", "div", "span", "a", "b", "i", "u", "s", "strike", "em", "strong", "small", "sub", "sup", "mark",
    "abbr", "cite", "q", "blockquote", "pre", "code", "kbd", "samp", "var", "ul", "ol", "li", "dl", "dt", "dd",
    "table", "thead", "tbody", "tfoot", "tr", "td", "th", "caption", "colgroup", "col", "h1", "h2", "h3", "h4", "h5",
    "h6", "img", "figure", "figcaption", "center", "font", "address", "article", "section", "header", "footer",
    "main", "nav", "aside", "wbr", "time", "details", "summary", "style",
];

/// Whether a tag may carry an attribute the sanitizer writes (tests/sanitize.rs's `may_carry`).
fn may_carry(tag: &str, attr: &str) -> bool {
    const GLOBAL: &[&str] = &[
        "dir", "title", "lang", "align", "colspan", "rowspan", "width", "height", "valign", "span", "start",
        "datetime", "style",
    ];
    GLOBAL.contains(&attr)
        || matches!(
            (tag, attr),
            ("a", "href" | "rel" | "target")
                | ("img", "src" | "alt" | "border")
                | ("table", "bgcolor" | "border" | "cellpadding" | "cellspacing")
                | ("thead" | "tbody" | "tfoot" | "tr" | "td" | "th", "bgcolor")
                | ("font", "color" | "face" | "size")
                | ("details", "class")
        )
}

/// Whether a browser would read `url` as one of the kept schemes (tests/sanitize.rs's `scheme_is_kept`). It drops the
/// C0 controls and spaces around a URL and every tab and line break in it, and a URL that names no scheme goes
/// nowhere but the frame's own document.
fn scheme_is_kept(url: &str, data_allowed: bool) -> bool {
    let url: String =
        url.trim_matches(|c: char| c <= ' ').chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).collect();
    let Some((scheme, rest)) = url.split_once(':') else { return true };
    let is_scheme = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    if !is_scheme {
        return true;
    }
    match scheme.to_ascii_lowercase().as_str() {
        "http" | "https" | "mailto" | "cid" => true,
        "data" => {
            data_allowed
                && ["png;", "jpg;", "jpeg;", "gif;", "webp;", "bmp;"]
                    .iter()
                    .any(|t| rest.to_ascii_lowercase().strip_prefix("image/").is_some_and(|after| after.starts_with(t)))
        }
        _ => false,
    }
}

/// What CSS the sanitizer wrote would run or, with images blocked, load: the Python test's reading of a `style`.
fn css_acts(css: &str, load_images: bool) -> bool {
    let plain: String = css.chars().filter(|c| *c > ' ' && !('\u{7f}'..='\u{9f}').contains(c)).collect();
    let plain = plain.to_lowercase();
    let runs = ["expression(", "javascript:", "vbscript:", "-moz-binding", "behavior:", "@import"];
    let loads = ["url(http", "url(\"http", "url('http", "url(//", "url(\"//", "url('//"];
    runs.iter().any(|run| plain.contains(run)) || (!load_images && loads.iter().any(|load| plain.contains(load)))
}

/// What `out`, read as a browser reads it, holds that the sanitizer may not write, or None: an element or attribute
/// off the allowlist, a handler, a URL of a scheme not kept, an image's source while images are blocked, CSS that
/// runs or loads, a sheet that could end early, a comment.
fn wrong(out: &str, load_images: bool) -> Option<String> {
    let mut in_style = false;
    for token in read(out) {
        match token {
            Read::Start { name, attrs, .. } => {
                if !WRITTEN.contains(&name.as_str()) {
                    return Some(format!("<{name}> written"));
                }
                in_style = name == "style";
                for (attr, value) in &attrs {
                    if attr.starts_with("on") || !may_carry(&name, attr) {
                        return Some(format!("{attr} on <{name}>"));
                    }
                    if (attr == "href" || attr == "src") && !scheme_is_kept(value, name == "img" && load_images) {
                        return Some(format!("{attr}={value:?}"));
                    }
                    if name == "img" && attr == "src" && !load_images {
                        return Some("an image's source while images are blocked".to_owned());
                    }
                    if attr == "style" && css_acts(value, load_images) {
                        return Some(format!("style={value:?}"));
                    }
                }
            }
            Read::End { name } => {
                if !WRITTEN.contains(&name.as_str()) {
                    return Some(format!("</{name}> written"));
                }
                in_style = false;
            }
            Read::Text(text) => {
                if in_style && (text.contains('<') || css_acts(&text, load_images)) {
                    return Some(format!("a sheet holding {text:?}"));
                }
            }
            Read::Comment(text) => return Some(format!("a comment written, {text:?}")),
        }
    }
    None
}

/// Holds what `html` sanitizes to, with images blocked and loaded: it is safe, and it is a fixed point, sanitizing
/// again giving the same. The fold is the sanitizer's own and no part of the message (a second sanitizing would fold
/// the fold), so with it the output is the same but for the fold, which `without_fold` takes out.
fn held(html: &str) -> Result<(), String> {
    for load_images in [false, true] {
        let out = sanitize(html, load_images, false).html;
        if let Some(what) = wrong(&out, load_images) {
            return Err(format!("{what}, images {load_images}: {out:?}"));
        }
        let again = sanitize(&out, load_images, false).html;
        if again != out {
            return Err(format!("images {load_images}: sanitized to {out:?}, and that to {again:?}"));
        }
        let folded = sanitize(html, load_images, true).html;
        if let Some(what) = wrong(&folded, load_images) {
            return Err(format!("{what}, images {load_images}, folded: {folded:?}"));
        }
        if without_fold(&folded) != out {
            return Err(format!("images {load_images}: {out:?} unfolded, and folded {folded:?}"));
        }
    }
    Ok(())
}

/// Holds each case to what it writes, whether images load and whether a quote folds, with nothing blocked to count,
/// and to `held`.
fn writes(cases: &[(&str, &str)]) {
    for (html, out) in cases {
        for load_images in [false, true] {
            for fold in [false, true] {
                let got = sanitize(html, load_images, fold);
                assert_eq!((got.html.as_str(), got.blocked), (*out, Blocked::default()), "{html:?}");
            }
        }
        if let Err(said) = held(html) {
            panic!("{html:?}: {said}");
        }
    }
}

// -- the mutations tests/sanitize.rs has no case for -----------------------------------------------------------------

#[test]
fn an_isindex_goes_with_the_script_its_action_names() {
    writes(&[("<isindex action=javascript:alert(1) type=image>", "")]);
}

#[test]
fn a_videos_source_goes_with_its_handler() {
    writes(&[("<video><source onerror=alert(1)></video>", "")]);
}

#[test]
fn a_handler_on_the_html_element_goes_with_it() {
    writes(&[("<html onmouseover=alert(1)>", "")]);
}

#[test]
fn a_srcset_naming_a_script_is_dropped_from_its_image() {
    writes(&[("<img srcset=\"x.png 1x, javascript:alert(1) 2x\">", "<img/>")]);
}

/// A browser moves the `<mglyph>`, the `<mi>` or the `<svg>` out of the table and into the `<math>`, where the
/// `<style>` after it is the math's or the svg's and holds markup, so its `<img>` is an element. The sanitizer keeps
/// to the `</math>` it never finds, and writes nothing of any of them.
#[test]
fn html_nested_through_math_and_svg_is_dropped_with_them() {
    writes(&[
        ("<math><mtext><table><mglyph><style><img src=x onerror=alert(1)>", ""),
        ("<math><mi><table><mi><svg><style><img src=x onerror=alert(1)>", ""),
        ("<form><math><mtext></form><form><mglyph><style></math><img src onerror=alert(1)>", ""),
    ]);
}

/// `<!-->` is a comment already ended, so the image is an element and the `-->` after it text.
#[test]
fn an_empty_comment_hides_nothing_of_what_follows_it() {
    writes(&[("<!--><img src=x onerror=alert(1)>-->", "<img/>--&gt;")]);
}

/// A parser that takes a select's `<style>` for an element reads the `</select>` and the image as its text, and one
/// that ignores it there reads the image as an element. The sanitizer writes neither.
#[test]
fn a_style_in_a_select_brings_no_image_out_of_it() {
    writes(&[("<select><style></select><img src=x onerror=alert(1)>", "")]);
}

// -- the fixed point, over what the Python tests named ---------------------------------------------------------------

/// tests/security/test_sanitize.py's attacks, which tests/sanitize.rs holds to the allowlist, here for the fixed
/// point; and test_sanitize_in_browsers.py's mutations.
const NAMED: &[&str] = &[
    "<script>alert(1)</script>x",
    "<img src=x onerror=alert(1)>",
    "<img src=x ONERROR=alert(1)>",
    "<img\tsrc=x\nonerror=alert(1)>",
    "<svg/onload=alert(1)>",
    "<svg><script>alert(1)</script></svg>",
    "<a href='javascript:alert(1)'>c</a>",
    "<a href='java\tscript:alert(1)'>c</a>",
    "<a href='&#106;avascript:alert(1)'>c</a>",
    "<a href='vbscript:x'>c</a>",
    "<a href='data:text/html,<script>alert(1)</script>'>c</a>",
    "<a href='//evil/track'>c</a>",
    "<iframe src='x'></iframe>",
    "<object data='x'></object>",
    "<form action='/x'><input></form>",
    "<base href='http://evil/'>b",
    "<meta http-equiv=refresh content='0;url=evil'>b",
    "<style>body{x:url(http://track)}</style>v",
    "<p style='background:url(javascript:alert(1))'>t</p>",
    "<td background='http://evil/o.gif'>x</td>",
    "<font color='expression(alert(1))'>x</font>",
    "<img src='data:image/svg+xml;base64,PHN2Zz4='>",
    "<div title='\"></div><img src=x onerror=alert(1)>'>hi</div>",
    "<a href='http://ok' title='x\" onmouseover=\"alert(1)'>y</a>",
    // The mutations.
    "<svg><style><img src=x onerror=alert(1)></style></svg>",
    "<math><mtext><table><mglyph><style><img src=x onerror=alert(1)>",
    "<math><mi><table><mi><svg><style><img src=x onerror=alert(1)>",
    "<noscript><p title=\"</noscript><img src=x onerror=alert(1)>\">",
    "<form><math><mtext></form><form><mglyph><style></math><img src onerror=alert(1)>",
    "<svg></p><style><a id=\"</style><img src=1 onerror=alert(1)>\">",
    "<!--><img src=x onerror=alert(1)>-->",
    "<![CDATA[><img src=x onerror=alert(1)>]]>",
    "<xmp><img src=x onerror=alert(1)></xmp>",
    "<textarea><img src=x onerror=alert(1)></textarea>",
    "<template><img src=x onerror=alert(1)></template>",
    "<plaintext><img src=x onerror=alert(1)>",
    "<select><style></select><img src=x onerror=alert(1)>",
    "<a href=\"  javascript:alert(1)\">a</a>",
    "<a href=\"jav&#x09;ascript:alert(1)\">a</a>",
    "<a href=\"&#x6A;&#x61;vascript:alert(1)\">a</a>",
    "<a href=\"javascript&colon;alert(1)\">a</a>",
    "<img srcset=\"x.png 1x, javascript:alert(1) 2x\">",
    "<object data=\"javascript:alert(1)\"></object>",
    "<embed src=\"javascript:alert(1)\">",
    "<isindex action=javascript:alert(1) type=image>",
    "<details open ontoggle=alert(1)>",
    "<video><source onerror=alert(1)></video>",
    "<body onload=alert(1)>",
    "<html onmouseover=alert(1)>",
    "<iframe srcdoc=\"<script>alert(1)</script>\"></iframe>",
    "<svg><foreignObject><img src=x onerror=alert(1)></foreignObject></svg>",
    "<math><annotation-xml encoding=\"text/html\"><img src=x onerror=alert(1)></annotation-xml></math>",
    "<img src=https://tracker.example.test/p.gif>",
    "<p style=\"background:url('https://tracker.example.test/p.gif')\">t</p>",
    "<table background=https://tracker.example.test/p.gif><tr><td>t</td></tr></table>",
];

#[test]
fn what_an_attack_sanitizes_to_is_safe_and_its_own_sanitizing() {
    for attack in NAMED {
        if let Err(said) = held(attack) {
            panic!("{attack:?}: {said}");
        }
    }
}

/// A folded quote is behind the sanitizer's own toggle, which is no part of the message: taken out, what is left is
/// what the message sanitizes to unfolded. `held` holds every input to that, and none above opens a fold.
#[test]
fn a_fold_adds_nothing_but_itself() {
    let quoted = "<p onclick=alert(1)>a</p><blockquote><svg><style><img src=x onerror=alert(1)></style></svg>q";
    assert!(sanitize(quoted, false, true).html.contains("mm-quote"));
    if let Err(said) = held(quoted) {
        panic!("{quoted:?}: {said}");
    }
}

// -- the seeded run --------------------------------------------------------------------------------------------------

/// What the attacks are made of: test_sanitize_in_browsers.py's pieces, and a quote for the fold.
#[rustfmt::skip]
const PIECES: &[&str] = &[
    "<svg>", "</svg>", "<math>", "</math>", "<mtext>", "<mglyph>", "<mi>", "<style>", "</style>", "<table>", "</table>",
    "<select>", "</select>", "<noscript>", "</noscript>", "<template>", "</template>", "<form>", "</form>",
    "<p title=\"", "\">", "<!--", "-->", "<![CDATA[", "]]>", "<img src=x onerror=alert(1)>",
    "<a href=javascript:alert(1)>a</a>", "</p>", "<xmp>", "</xmp>", "<textarea>", "</textarea>", "<foreignObject>",
    "<desc>", "<annotation-xml encoding=\"text/html\">", "<div>", "</div>", "<b>", "text",
    "&lt;img src=x onerror=alert(1)&gt;", "\u{0}", "<iframe>", "<script>", "</script>",
    "<a href='https://example.test/'>link</a>", "<img src=https://tracker.example.test/p.gif>", "<br/>", "<option>",
    "<frameset>", "<object>", "<base href=//evil.example.test/>", "<p style='color:red'>", "<td>",
    // The quote.
    "<blockquote>", "</blockquote>",
];

/// How many inputs are drawn: five times the Python run's 4,000, as each costs a browser nothing here.
const DRAWN: usize = 20_000;

/// xorshift64*: enough to spread inputs over `PIECES`, the same on every run.
struct Draw(u64);

impl Draw {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    /// One to seven pieces, as the Python run drew them.
    fn input(&mut self) -> String {
        (0..=self.below(7)).map(|_| PIECES[self.below(PIECES.len())]).collect()
    }
}

#[test]
fn what_a_drawn_input_sanitizes_to_is_safe_and_its_own_sanitizing() {
    let mut draw = Draw(0x6d61_696c_6d69_6e64);
    let mut longest = 0;
    for index in 0..DRAWN {
        let input = draw.input();
        longest = longest.max(input.len());
        if let Err(said) = held(&input) {
            panic!("input {index} of the seed, {input:?}: {said}");
        }
    }
    // The run drew what it says it did: inputs of several pieces, not 20,000 empty strings.
    assert!(longest > 100, "the longest input drawn was {longest} bytes");
}

// -- what the sanitizer doesn't hold ----------------------------------------------------------------------------------

/// A browser reads `&#13;` as a carriage return, and reads a carriage return written as itself as a line feed, as it
/// reads every line break. The sanitizer writes the one the reference named as itself, in text and in a value, so its
/// output reads back with a line feed there: `a&#13;b` is written `a\rb`, and that is sanitized to `a\nb`. None of the
/// pieces above names one.
#[test]
#[ignore = "a carriage return that a character reference named should be written so that it reads back as written \
            (as &#13;, or as the line feed it becomes): it is written as itself, and the output is no fixed point"]
fn a_carriage_return_a_reference_named_is_written_as_it_reads_back() {
    for html in ["a&#13;b", "<p title='a&#13;b'>c</p>"] {
        if let Err(said) = held(html) {
            panic!("{html:?}: {said}");
        }
    }
}
