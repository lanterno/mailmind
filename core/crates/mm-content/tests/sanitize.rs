//! The HTML sanitizer: every expected value here is what `sanitize` gives for an input. Where a browser's reading of
//! the input decides the answer, the test says what a browser reads. Every output, hostile input's above all, is read
//! back as a browser would read it and held to the allowlist.

use mm_content::sanitize::{Blocked, FOLD_CLOSE, FOLD_OPEN, Read, read, sanitize, without_fold};

/// The tags the sanitizer may write: its allowlist, and the `<style>` holding a sanitized sheet.
#[rustfmt::skip]
const WRITTEN: &[&str] = &[
    "p", "br", "hr", "div", "span", "a", "b", "i", "u", "s", "strike", "em", "strong", "small", "sub", "sup", "mark",
    "abbr", "cite", "q", "blockquote", "pre", "code", "kbd", "samp", "var", "ul", "ol", "li", "dl", "dt", "dd",
    "table", "thead", "tbody", "tfoot", "tr", "td", "th", "caption", "colgroup", "col", "h1", "h2", "h3", "h4", "h5",
    "h6", "img", "figure", "figcaption", "center", "font", "address", "article", "section", "header", "footer",
    "main", "nav", "aside", "wbr", "time", "details", "summary", "style",
];

/// Whether a tag may carry an attribute the sanitizer writes.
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

/// Whether a browser would read `url` as one of the kept schemes. It drops the C0 controls and spaces around a URL
/// and every tab and line break in it. A URL that names no scheme is relative to the frame's own document, and goes
/// nowhere else.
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

/// Reads `out` as a browser would and holds every token to what the sanitizer may write.
fn assert_safe(out: &str, load_images: bool) {
    let mut in_style = false;
    for token in read(out) {
        match token {
            Read::Start { name, attrs, .. } => {
                assert!(WRITTEN.contains(&name.as_str()), "<{name}> written: {out:?}");
                in_style = name == "style";
                for (attr, value) in &attrs {
                    assert!(!attr.starts_with("on"), "{attr} on <{name}>: {out:?}");
                    assert!(may_carry(&name, attr), "{attr} on <{name}>: {out:?}");
                    if attr == "href" || attr == "src" {
                        assert!(scheme_is_kept(value, name == "img" && load_images), "{attr}={value:?}: {out:?}");
                    }
                    if name == "img" && attr == "src" {
                        assert!(load_images, "an image's source while images are blocked: {out:?}");
                    }
                }
            }
            Read::End { name } => {
                assert!(WRITTEN.contains(&name.as_str()), "</{name}> written: {out:?}");
                in_style = false;
            }
            Read::Text(text) => assert!(!in_style || !text.contains('<'), "a sheet holding <: {out:?}"),
            Read::Comment(text) => panic!("a comment written, {text:?}: {out:?}"),
        }
    }
}

fn blocked(images: usize, links: usize, css_urls: usize) -> Blocked {
    Blocked { images, links, css_urls }
}

/// Sanitizes each case, holds it to its expected output and counts, and checks the output is safe.
fn holds(cases: &[(&str, bool, bool, &str, [usize; 3])]) {
    for (html, load_images, fold, out, [images, links, css_urls]) in cases {
        let got = sanitize(html, *load_images, *fold);
        assert_eq!((got.html.as_str(), got.blocked), (*out, blocked(*images, *links, *css_urls)), "{html:?}");
        assert_safe(&got.html, *load_images);
    }
}

/// The attacks: a representative of each class a red team tried.
const ATTACKS: &[&str] = &[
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
    // The same with their character references decoded first.
    "<a href='javascript:alert(1)'>c</a>",
    // The frame tests' messages.
    "<p id=\"said\">Hello</p>\n<script>parent.document.body.dataset.pwned = \"script\"</script>\n\
     <img src=\"https://tracker.example.test/pixel.png\" alt=\"tracker\">\n\
     <img src=\"data:,\" onerror=\"parent.document.body.dataset.pwned = 'onerror'\">\n\
     <svg onload=\"parent.document.body.dataset.pwned = 'svg'\"></svg>\n\
     <iframe srcdoc=\"&lt;script&gt;top.document.body.dataset.pwned = 'nested'&lt;/script&gt;\"></iframe>\n\
     <iframe src=\"https://evil.example.test/frame\"></iframe>\n\
     <object data=\"https://evil.example.test/object\"></object>\n\
     <link rel=\"stylesheet\" href=\"https://evil.example.test/style.css\">\n\
     <style>@import url(https://evil.example.test/import.css); body{background:url(https://tracker.example.test/bg.png)}</style>\n\
     <meta http-equiv=\"refresh\" content=\"0;url=https://evil.example.test/refresh\">\n\
     <base href=\"https://evil.example.test/\">\n\
     <form action=\"https://evil.example.test/form\"><button id=\"go\">Go</button></form>\n\
     <a id=\"js\" href=\"javascript:parent.document.body.dataset.pwned = 'href'\">click</a>",
    "<!doctype html><html><head>\n<script>fire()</script>\n<script src=\"/assets/theme.js\"></script>\n\
     <meta http-equiv=\"refresh\" content=\"0;url=javascript:fire()\">\n\
     <link rel=\"stylesheet\" href=\"https://away.example.test/sheet.css\">\n\
     <style>@import url(https://away.example.test/import.css); body { background: url(https://away.example.test/back.png) }</style>\n\
     </head><body onload=\"fire()\">\n<p>A message with everything in it</p>\n<script>fire()</script>\n\
     <img src=\"data:,\" onerror=\"fire()\">\n<img src=\"https://away.example.test/pixel.png\"><img src=\"/api/folders\">\n\
     <svg onload=\"fire()\"><script>fire()</script></svg>\n<details open ontoggle=\"fire()\">more</details>\n\
     <input autofocus onfocus=\"fire()\">\n<video src=\"data:,\" onerror=\"fire()\"></video>\n\
     <math><mtext><table><mglyph><style><img src=\"data:,\" onerror=\"fire()\"></style></mglyph></table></mtext></math>\n\
     <iframe srcdoc=\"<script>fire()</script>\"></iframe>\n<object data=\"javascript:fire()\"></object>\n\
     <embed src=\"javascript:fire()\">\n<a href=\"javascript:fire()\">a link</a>\n\
     <form action=\"javascript:fire()\"><button>go</button></form>\n</body></html>",
    "<p onclick=\"parent.pwned=1\">Hello</p><script>parent.pwned=1</script>\
     <img src=\"https://tracker.example.test/pixel.png\" alt=\"tracker\">",
    // Breaking out of the raw text a browser reads, and back into it.
    "<style>p{color:red}</style><script>alert(1)</script>",
    "<p style='font-family:\"</style><script>alert(1)</script>\"'>x</p>",
    "<title></title><img src=x onerror=alert(1)>",
    "<textarea><img src=x onerror=alert(1)></textarea>",
    "<noscript><img src=x onerror=alert(1)></noscript>",
    "<xmp></xmp><img src=x onerror=alert(1)>",
    "<svg><style><img src=x onerror=alert(1)></style></svg>",
    "<svg><![CDATA[<img src=x onerror=alert(1)>]]></svg><img src=x onerror=alert(1)>",
    "<math><style><img src=x onerror=alert(1)></style></math>",
    "<script><!--<script></script><img src=x onerror=alert(1)></script>",
    "<plaintext><img src=x onerror=alert(1)>",
    "<a href=\"https://example.test/\" href=\"javascript:alert(1)\">x</a>",
    "<a href=\"javascript:alert(1)\" href=\"https://example.test/\">x</a>",
    "<img src=\"https:\u{0}//example.test/\" onerror\u{0}=alert(1)>",
    "<a href=\"java&#0;script:alert(1)\">x</a>",
    "<a href=\"&#x6A;ava&#x09;script&colon;alert(1)\">x</a>",
    "<a href=\"\u{1}javascript:alert(1)\">x</a>",
    "<a href=\" javascript:alert(1)\">x</a>",
    "<img src=\"data:image/png;base64,AA\" onload=alert(1)>",
    "<img src=\"DATA:image/svg+xml,<svg onload=alert(1)>\">",
    "<p style=\"background:url(&quot;javascript:alert(1)&quot;)\">x</p>",
    "<p style=\"background:url(data:image/png;base64,AA)\" onmouseover=alert(1)>x</p>",
    "<img src=x onerror=alert(1)//>",
    "<img/src=x/onerror=alert(1)>",
    "<a/href=javascript:alert(1)>x</a>",
    "<p =x onclick=alert(1)>y</p>",
    "<p \"onclick\"=alert(1)>y</p>",
    "<<script>script>alert(1)<</script>/script>",
    "<scr<script>ipt>alert(1)</script>",
    "<div style=\"width:expression(alert(1))\">x</div>",
    "<blockquote cite=\"javascript:alert(1)\" onclick=alert(1)>q</blockquote>",
    "<details open ontoggle=alert(1)><summary onclick=alert(1)>s</summary></details>",
    "<a href=\"https://example.test/\" target=\"_self\" rel=\"opener\">x</a>",
    // A head's sheets, which are kept.
    "<head><style>@import url(https://e.example.test/i.css); p{background:url(javascript:alert(1))}</style></head>x",
    "<head><style></style><script>alert(1)</script><style>p{x:expression(alert(1))}</style></head>",
    "<head><noscript><style></noscript><img src=x onerror=alert(1)></style></noscript></head>",
    "<head><style>p{font-family:\"</style><img src=x onerror=alert(1)>\"}</style>",
    // A form, button or select a browser ends early, and what follows it.
    "<form><form></form><script>alert(1)</script><img src=x onerror=alert(1)></form>",
    "<button><button></button><img src=x onerror=alert(1)><a href='javascript:alert(1)'>x</a></button>",
    "<select><select><img src=x onerror=alert(1)><svg onload=alert(1)>",
    "<select><input><form action='https://e.example.test/'><input name=p></form>",
    "<form><table></form><img src=x onerror=alert(1)></table>",
    "<button><svg><button></svg><script>alert(1)</script></button>",
    "<form><template><form></template></form><iframe src='https://e.example.test/'></iframe>",
    "<button><svg><foreignObject><style></button><img src=x onerror=alert(1)></style>",
    "<form><style></form><img src=x onerror=alert(1)></style></form><object data=x></object>",
    // What a browser shows of a dropped element: a <noscript>'s, an <object>'s fallback, an unclosed <xml>'s, and
    // the HTML it breaks out of an <svg> or <math> to show.
    "<noscript><script>alert(1)</script><img src=x onerror=alert(1)><a href='javascript:alert(1)'>x</a></noscript>",
    "<noscript><p title=\"</noscript><img src=x onerror=alert(1)>\"></p></noscript>",
    "<noscript><style>@import url(https://e.example.test/i.css);</style><iframe src='https://e.example.test/'>",
    "<object data='javascript:alert(1)'><embed src='javascript:alert(1)'><param name=movie value=x.swf>fb</object>",
    "<object data=x><iframe srcdoc='<script>alert(1)</script>'></iframe><form action='https://e.example.test/'>",
    "<object data=x><svg onload=alert(1)><script>alert(1)</script></svg><img src=x onerror=alert(1)></object>",
    "<xml><script>alert(1)</script><img src=x onerror=alert(1)><a href='javascript:alert(1)'>x</a>",
    "<xml><img src=x onerror=alert(1)></xml><img src=x onerror=alert(1)>",
    "<xml><style></xml><img src=x onerror=alert(1)></style>",
    "<xml><svg><style></xml><img src=x onerror=alert(1)></style>",
    "<svg><p><img src=x onerror=alert(1)><a href='javascript:alert(1)'>x</a></p></svg>",
    "<svg></p><style><a id=\"</style><img src=1 onerror=alert(1)>\">",
    "<math><b><style><img src=x onerror=alert(1)></style><script>alert(1)</script></b></math>",
    "<svg><font color='expression(alert(1))' onmouseover=alert(1)>x</font>",
    "<svg><table><tr><td background='http://evil/o.gif' onclick=alert(1)>x</td></tr></table>",
    "<math><annotation-xml encoding=text/html><p><img src=x onerror=alert(1)></p></annotation-xml></math>",
    "<form><svg><p>x</p><input name=p></form><img src=x onerror=alert(1)>",
    "<button><svg></p><button onclick=alert(1)>x</button></svg></button>",
];

#[test]
fn nothing_dangerous_survives_whatever_the_message_holds() {
    for attack in ATTACKS {
        for load_images in [false, true] {
            for fold in [false, true] {
                let out = sanitize(attack, load_images, fold).html;
                assert_safe(&out, load_images);
                assert!(!out.contains("alert(1)") || !out.contains("<script"), "{attack:?} gave {out:?}");
            }
        }
    }
}

#[test]
fn nothing_of_a_dropped_element_is_shown() {
    holds(&[
        ("<script>alert(1)</script>x", false, true, "x", [0, 0, 0]),
        ("<svg><script>alert(1)</script></svg>", false, true, "", [0, 0, 0]),
        ("<iframe src='x'></iframe>", false, true, "", [0, 0, 0]),
        ("<object data='x'></object>", false, true, "", [0, 0, 0]),
        ("<form action='/x'><input></form>", false, true, "", [0, 0, 0]),
        ("<base href='http://evil/'>b", false, true, "b", [0, 0, 0]),
        ("<meta http-equiv=refresh content='0;url=evil'>b", false, true, "b", [0, 0, 0]),
        ("<template><p>t</p></template>after", false, true, "after", [0, 0, 0]),
        // A browser shows a <noscript>'s content and an <object>'s fallback, but these hide it (see below).
        ("<noscript hidden><p>n</p></noscript>after", false, true, "after", [0, 0, 0]),
        ("<object type='image/png'><p>o</p></object>after", false, true, "after", [0, 0, 0]),
        ("<select><option>o</option></select>after", false, true, "after", [0, 0, 0]),
        ("<button>b</button>after", false, true, "after", [0, 0, 0]),
        ("<form><input value=x>f</form>after", false, true, "after", [0, 0, 0]),
        ("<svg><svg>a</svg>b</svg>after", false, true, "after", [0, 0, 0]),
        ("<title>a<b>c</b></title>after", false, true, "after", [0, 0, 0]),
        ("<textarea>a &amp; <b>c</b></textarea>after", false, true, "after", [0, 0, 0]),
        ("<script>if (a < b) { x = '</scr' + 'ipt>' }</script>after", false, true, "after", [0, 0, 0]),
        ("<!doctype html><html><head><title>T</title></head><body>B</body></html>", false, true, "B", [0, 0, 0]),
        (
            "<head><title>T</title><meta name=x><script>s</script></head><body><p>x</p></body>",
            false,
            true,
            "<p>x</p>",
            [0, 0, 0],
        ),
        // <embed> holds nothing and has no end tag: the tag goes and what follows it stays.
        ("<embed src=x>after", false, true, "after", [0, 0, 0]),
        (
            "<p>a<embed src='https://e.example.test/x.swf' type=application/x-shockwave-flash>b</p>c",
            false,
            true,
            "<p>ab</p>c",
            [0, 0, 0],
        ),
        ("<embed src=x></embed>after<embed>", false, true, "after", [0, 0, 0]),
        // A browser shows nothing of a <noembed> or <noframes>: Chromium shows ac, d and y here.
        ("<p>a<noembed>b<b>x</b></noembed>c</p>", false, true, "<p>ac</p>", [0, 0, 0]),
        ("<p>a<noframes>b<b>x</b></noframes>c</p>", false, true, "<p>ac</p>", [0, 0, 0]),
        ("<noembed><noembed>b</noembed>c</noembed>d", false, true, "cd", [0, 0, 0]),
        ("<noembed>the rest", false, true, "", [0, 0, 0]),
        ("<head><noembed>x</noembed>y", false, true, "y", [0, 0, 0]),
        ("<head><noframes>x</noframes>y", false, true, "y", [0, 0, 0]),
    ]);
}

/// A message may leave its `</head>` out. A browser ends the head at the first tag that can't be in one, or at text,
/// and shows the rest. Chromium shows the text of each written here.
#[test]
fn a_head_ends_where_a_browser_ends_it() {
    holds(&[
        ("<html><head><meta charset=utf-8><title>T</title><body><p>Hello</p>", false, true, "<p>Hello</p>", [0, 0, 0]),
        ("<head><title>T</title><p>Hello", false, true, "<p>Hello", [0, 0, 0]),
        (
            "<head><meta name=x><link rel=icon href=x><base href=x>\n<div>D</div>",
            false,
            true,
            "<div>D</div>",
            [0, 0, 0],
        ),
        // Text ends it, past the spaces that lead it; a character reference is text.
        ("<head>  \n Hello <b>x</b>", false, true, "Hello <b>x</b>", [0, 0, 0]),
        ("<head><script>a</script>&nbsp;Hi", false, true, "\u{a0}Hi", [0, 0, 0]),
        // Raw text and a template don't.
        ("<head><title>a</head>b</title>c", false, true, "c", [0, 0, 0]),
        ("<head><template><p>t</p></template><p>y", false, true, "<p>y", [0, 0, 0]),
        ("<head><template></head><p>t</p></template>z", false, true, "z", [0, 0, 0]),
        // The frame runs no script, so a <noscript> holds markup, and a tag a head can't hold ends both.
        ("<head><noscript><p>n</p></noscript>after", false, true, "<p>n</p>after", [0, 0, 0]),
        // An end tag but these four is ignored, and so is a second <head>.
        ("<head></p>Hello", false, true, "Hello", [0, 0, 0]),
        ("<head><style>p{}</style></body>Hello", false, true, "Hello", [0, 0, 0]),
        ("<head><head></head>Hello", false, true, "Hello", [0, 0, 0]),
        ("<p>a<head><title>t</title>b", false, true, "<p>ab", [0, 0, 0]),
        ("<head><title>T</title></head><body>B</body>", false, true, "B", [0, 0, 0]),
    ]);
}

/// A head's style sheet applies as one in the body does, and Chromium applies one in a head's `<noscript>` too, with
/// scripting off. Dropped with the head, they would leave a newsletter styled from its head plainer than sent.
#[test]
fn a_heads_style_sheet_is_kept() {
    holds(&[
        (
            "<html><head><style>p{color:red}</style></head><body><p>x</p></body></html>",
            false,
            true,
            "<style>p{color:red}</style><p>x</p>",
            [0, 0, 0],
        ),
        ("<head><style>p{color:red}</style><p>x", false, true, "<style>p{color:red}</style><p>x", [0, 0, 0]),
        (
            "<head><title>T</title><style>p{color:red}</style><meta name=x><style>b{color:blue}</style></head>B",
            false,
            true,
            "<style>p{color:red}</style><style>b{color:blue}</style>B",
            [0, 0, 0],
        ),
        (
            "<head><noscript><style>p{color:red}</style></noscript></head><p>x</p>",
            false,
            true,
            "<style>p{color:red}</style><p>x</p>",
            [0, 0, 0],
        ),
        // One never closed is written at the end, as one in the body is.
        ("<head><style>p{color:red}", false, true, "<style>p{color:red}</style>", [0, 0, 0]),
        // One in a <template> applies to nothing.
        ("<head><template><style>p{color:red}</style></template></head><p>x</p>", false, true, "<p>x</p>", [0, 0, 0]),
        // It is sanitized as any other sheet is, and what it blocks counts.
        (
            "<head><style>@import url(https://e.example.test/i.css); body{background:url(https://t.example.test/b.png)} \
             p{color:red;position:fixed}</style></head>v",
            false,
            true,
            "<style>p{color:red}</style>v",
            [0, 0, 1],
        ),
        (
            "<head><style>body{background:url(https://t.example.test/b.png)}</style></head>v",
            true,
            true,
            "<style>body{background:url(\"https://t.example.test/b.png\")}</style>v",
            [0, 0, 0],
        ),
        // Its raw text ends at its own end tag, and nothing in it is markup.
        (
            "<head><style>p{font-family:'</style><script>alert(1)</script>'}</style></head>x",
            false,
            true,
            "'}x",
            [0, 0, 0],
        ),
        ("<head><style><img src=x onerror=alert(1)></style></head>x", false, true, "x", [0, 0, 0]),
        // A sheet is no text to fold a quote under.
        (
            "<head><style>p{color:red}</style></head><blockquote>q</blockquote>",
            false,
            true,
            "<style>p{color:red}</style><blockquote>q</blockquote>",
            [0, 0, 0],
        ),
    ]);
}

/// Holds each case to what it writes, with images blocked, folded, and nothing blocked to count.
fn shows(cases: &[(&str, &str)]) {
    for (html, out) in cases {
        holds(&[(html, false, true, out, [0, 0, 0])]);
    }
}

/// A browser ends a form at the first `</form>` in it, ignoring a form nested in it, and a button or select at one of
/// its own nested in it. Skipping each to the end tag that balances its count would lose the text between. Chromium
/// shows what each writes here once its forms, buttons, selects, svgs and templates are taken out.
#[test]
fn a_form_button_or_select_ends_where_a_browser_ends_it() {
    shows(&[
        ("<form>a<form>b</form>c</form>d", "cd"),
        ("<form>a<form>b</form>c<form>d</form>e", "ce"),
        ("<button>a<button>b</button>c</button>d", "cd"),
        ("<select>a<select>b</select>c</select>d", "bcd"),
        ("<select><select>x", "x"),
        ("<select><option>a<select>b</select>c</select>d", "bcd"),
        // An <input> ends a select too, and is dropped after it.
        ("<select><input>after", "after"),
        ("<select><option>a</option><input>b</select>c", "bc"),
        // A stray end tag is ignored.
        ("<form>a</form>b</form>c", "bc"),
        ("<button>a</button>b</button>c", "bc"),
        ("<select>a</select>b</select>c", "bc"),
    ]);
}

/// A form's end tag takes the form alone off what a browser has open, so it ends the form where nothing else is left
/// open: where what a browser closes by itself is, and where what is open closed in order.
#[test]
fn a_form_ends_where_nothing_is_left_open_in_it() {
    shows(&[
        ("<form><p>a<form>b</form>c</form>d", "cd"),
        ("<form><option>x<option>y<form>a</form>b</form>c", "bc"),
        ("<form><div>a<form>b</form>c</div></form>d", "d"),
        ("<form><input>a<form>b</form>c", "c"),
        ("<form><a>x<a>y</a></form>z", "z"),
        ("<form><h1>x<h2>y</h2>z<form>a</form>b</form>c", "bc"),
        ("<form><h1>x</h2>y<form>a</form>b</form>c", "bc"),
        ("<form><p>x<div>y</p>z</div>w<form>a</form>b</form>c", "bc"),
        ("<form><p>x<li>y</p>z<form>a</form>b</form>c", "bc"),
        ("<form><div><span>x</div>y<form>a</form>b</form>c", "bc"),
        ("<form><div><p>x</div>y<form>a</form>b</form>c", "bc"),
        ("<form><dl><dt>x<dd>y</dl>z<form>a</form>b</form>c", "bc"),
        ("<form><button>x<button>y</button>z<form>a</form>b</form>c", "bc"),
        ("<form><nobr>x<nobr>y</nobr>z<form>a</form>b</form>c", "bc"),
        ("<form><p><button>x</p>y</button>z<form>a</form>b</form>c", "bc"),
        ("<form><li><ul>x</li>y</ul>z<form>a</form>b</form>c", "bc"),
        ("<form><button><div>x<button>y</button>z<form>a</form>b</form>c", "bc"),
        // Raw text holds the end tag.
        ("<form><textarea></form>x</textarea>y</form>z", "z"),
        ("<form><style></form>x</style>y</form>z", "z"),
        ("<form><script></form>x</script>y</form>z", "z"),
        ("<form><title></form>x</title>y</form>z", "z"),
    ]);
}

/// A form's end tag takes the form off what a browser has open, but what it left open is still in it, and holds what
/// follows to where the last of that closes. Chromium shows what each writes here once its forms are taken out.
#[test]
fn what_a_form_left_open_at_its_end_tag_holds_what_follows() {
    shows(&[
        ("<form>a<div>b<form>c</form>d</div>e</form>f", "ef"),
        ("<form><b>x<form>y</form>z</b>w</form>v", "wv"),
        ("<form>a<div>b</form>c</div>d", "d"),
        ("<form><div><span>a</form>b</span>c</div>d", "d"),
        ("<form><div>a</form>b</span>c</div>d", "d"),
        ("<form><div>a</form>b<div>c</div>d</div>e", "e"),
        ("<form><div>a</form>b</p>c</div>d", "d"),
        ("<form><div>a</form>b</br>c</div>d", "d"),
        ("<form><div>a</form>b</body>c</div>d", "d"),
        ("<form><ul><li>a</form>b<li>c</ul>d", "d"),
        ("<form><dl><dt>a</form>b<dd>c</dl>d", "d"),
        ("<form><div><h1>a</form>b<h2>c</h2>d</div>e", "e"),
        ("<form><div><b>a</form>b</b>c</div>d", "d"),
        ("<form><div>a</form>b<table><tr><td>c</div>d</td></tr></table>e</div>f", "f"),
        ("<form><div>a</form>b<template>t</div></template>c</div>d", "d"),
        ("<form><div>a</form>b<object>o</div></object>c</div>d", "d"),
        ("<form><svg></form>after", ""),
        ("<form><svg></form><p>x</p>y", "<p>x</p>y"),
        ("<form><div><svg></form>a</div>b", "</div>b"),
        // A </p> or </br> breaks out of the <svg> past all it left open, and is read after the form.
        ("<form><svg></form></p>a", "</p>a"),
        ("<form><svg></form></br>a<b>b", "<br/>a<b>b"),
        // An ancestor's end tag, a cell of the table it stands in or an item of its list closes what the form left
        // open.
        ("<section><form><div>a</form>b</section>c", "<section></section>c"),
        ("<div><form><div>a</form>b</div>c</div>d", "<div>c</div>d"),
        (
            "<table><tr><td><form><div>a</form>b</td><td>c</td></tr></table>d",
            "<table><tr><td></td><td>c</td></tr></table>d",
        ),
        ("<table><tr><td><form><div>a</form>b<td>c</td></tr></table>d", "<table><tr><td><td>c</td></tr></table>d"),
        ("<ul><li><form><div>a</form>b<li>c</ul>d", "<ul><li><li>c</ul>d"),
        ("<a><form><span>a</form>b<a>c</a>d", "<a><a>c</a>d"),
    ]);
    // Where a tag may close what the sanitizer doesn't follow, the form ends before it, though Chromium may show
    // less: what it shows is in the comment.
    shows(&[
        // e: the new form is in the <div> the first left open, which holds d.
        ("<form><div>a</form>b<form>c</form>d</div>e", "d</div>e"),
        // c: the <g> holds b.
        ("<form><div><svg><g></form>a</g>b</div>c", "b</div>c"),
    ]);
}

/// In a table, a section or a row, outside a cell, a browser opens a `<form>` empty and closes it at once, and what
/// follows is the table's: Chromium shows it.
#[test]
fn a_form_in_a_table_outside_a_cell_is_empty() {
    shows(&[
        ("<table><tr><form><td>a</td></form><td>b</td></tr></table>c", "<table><tr><td>a</td><td>b</td></tr></table>c"),
        ("<table><form><tr><td>a</td></tr></table>b", "<table><tr><td>a</td></tr></table>b"),
        ("<table><tbody><form>a<tr><td>b</td></tr></table>c", "<table><tbody>a<tr><td>b</td></tr></table>c"),
    ]);
    // In a cell it holds what follows as anywhere else.
    shows(&[("<table><tr><td><form>a</td><td>b</td></tr></table>c", "<table><tr><td></td><td>b</td></tr></table>c")]);
}

/// A cell's end tag, or the next cell's or row's start tag, closes what the cell holds, an `<svg>`, `<math>`,
/// `<select>` or form dropped with it, as Chromium closes it. In an `<svg>` or `<math>` the start tag is theirs.
#[test]
fn a_cells_end_closes_what_is_dropped_in_it() {
    shows(&[
        ("<table><tr><td><svg><g>a</td><td>b</td></tr></table>c", "<table><tr><td></td><td>b</td></tr></table>c"),
        ("<table><tr><td><math><mi>a</td><td>b</td></tr></table>c", "<table><tr><td></td><td>b</td></tr></table>c"),
        (
            "<table><tr><td><select><option>a</td><td>b</td></tr></table>c",
            "<table><tr><td></td><td>b</td></tr></table>c",
        ),
        ("<table><tr><td><form><div>a</td><td>b</td></tr></table>c", "<table><tr><td></td><td>b</td></tr></table>c"),
        ("<table><tr><td><form>a<td>b</td></tr></table>c", "<table><tr><td><td>b</td></tr></table>c"),
        ("<table><tr><td><button>a<tr><td>b</td></tr></table>c", "<table><tr><td><tr><td>b</td></tr></table>c"),
        ("<table><tr><td><svg>a</tr>b</table>c", "<table><tr><td></tr>b</table>c"),
    ]);
    // There the start tag opens an element of theirs, and the end tag closes that first: a later end tag of the table
    // closes the cell.
    shows(&[
        ("<table><tr><td><svg>a<td>b</td></tr></table>c", "<table><tr><td></tr></table>c"),
        ("<table><tr><td><math>a<tr><td>b</td></tr></table>c", "<table><tr><td></table>c"),
        ("<table><tr><td><svg><td>a</td>b</svg>c</td></tr></table>d", "<table><tr><td>c</td></tr></table>d"),
    ]);
    // A table of its own stands between: the cell's end tag in it ends nothing.
    shows(&[(
        "<table><tr><td><form><table><tr><td>a</td></tr></table>b</form>c</td></tr></table>d",
        "<table><tr><td>c</td></tr></table>d",
    )]);
}

/// An end tag that nothing open in an `<svg>`, `<math>`, form or button answers reaches past it, and closes the
/// ancestor it names with it, as Chromium closes it.
#[test]
fn an_ancestors_end_tag_closes_what_is_dropped_in_it() {
    shows(&[
        ("<div><svg><g>a</div>after", "<div></div>after"),
        ("<span><svg>a</span>after", "<span></span>after"),
        ("<b><svg>a</b>after", "<b></b>after"),
        ("<ul><li><svg>a</li>after</ul>z", "<ul><li></li>after</ul>z"),
        ("<div><math>a</div>after", "<div></div>after"),
        ("<div><form><span>a</div>after", "<div></div>after"),
        ("<div><button><i>a</div>after", "<div></div>after"),
        ("<h1><button>a</h1>after", "<h1></h1>after"),
        ("<div><button><p>a</div>after", "<div></div>after"),
    ]);
    // A formatting element's end tag past special elements: a browser moves what each holds into a copy of the
    // formatting element, and closes what is open after the last, up to eight. A form or button is special itself.
    shows(&[
        ("<a><div><svg>y</a>z", "<a><div></a>z"),
        ("<b><div><p><svg>y</b>z", "<b><div><p></b>z"),
        ("<b><div><span><math>y</b>z", "<b><div><span></b>z"),
        ("<a><h1>x<li><svg>y</a>z", "<a><h1>x<li></a>z"),
        (&format!("<b>{}<svg>y</b>z", "<div>".repeat(7)), &format!("<b>{}</b>z", "<div>".repeat(7))),
        (&format!("<b>{}<svg>y</b>z", "<div>".repeat(8)), &format!("<b>{}", "<div>".repeat(8))),
        ("<a><div><form>y</a>z", "<a><div>"),
        ("<a><div><button>y</a>z", "<a><div>"),
        ("<b><table><tr><td><svg>y</b>z", "<b><table><tr><td>"),
    ]);
    // An element's end tag past it, again and again, is answered alike.
    shows(&[(
        &format!("<b>{}<svg>y{}z", "<div>".repeat(300), "</b>".repeat(10_000)),
        &format!("<b>{}", "<div>".repeat(300)),
    )]);
    // In an <svg> or <math> open last in a form or button, a browser reads an HTML end tag past them, and it reaches
    // the ancestor too, closing what it holds.
    shows(&[
        ("<pre><form><svg></pre></form>a<p>b", "<pre></pre>a<p>b"),
        ("<div><button><svg></div>a<p>b</p>", "<div></div>a<p>b</p>"),
        ("<div><form><svg><path></div>a", "<div></div>a"),
        ("<center><option>a<button><svg></center>b", "<center>a</center>b"),
        ("<form><div><svg></div>a</form>b", "b"),
        ("<applet><button><svg></applet>b", "b"),
    ]);
    // What is open in it answers the end tag first.
    shows(&[
        ("<div><button><div>a</div>b</button>c</div>d", "<div>c</div>d"),
        ("<div><svg><g>a</g>b</svg>c</div>d", "<div>c</div>d"),
    ]);
    // An <svg>'s or <math>'s element HTML is read in stops the end tag, and an <svg>'s own name in it is no HTML
    // element's: Chromium shows nothing past it.
    shows(&[
        ("<div><svg><foreignObject><p>a</div>after", "<div>"),
        ("<div><math><mi>a</div>after", "<div>"),
        ("<div><button><svg><foreignObject></div>after", "<div>"),
        ("<foreignObject><svg>a</foreignObject>after", ""),
    ]);
}

/// A special element's end tag that a body reads as any other's, from what is open last back to the first special
/// element, stops at a dropped form or button: Chromium leaves what follows in it.
#[test]
fn an_end_tag_read_as_any_others_stops_at_a_dropped_form_or_button() {
    shows(&[
        ("<p>a<noscript><form></noscript>b</form>c", "<p>ac"),
        ("<p>a<noscript><button></noscript>b</button>c", "<p>ac"),
        ("<noscript><div><svg></noscript>a", "<div>"),
    ]);
}

/// An `<applet>`'s, `<object>`'s or `<marquee>`'s end tag closes its element by scope, past a special element, and a
/// form or button dropped in it with it: Chromium shows what follows.
#[test]
fn an_applet_object_or_marquee_end_tag_closes_what_is_dropped_in_it() {
    shows(&[
        ("<applet code=A.class><form><p>a</applet>b<p>c</p>d", "b<p>c</p>d"),
        ("<applet><form><h1></applet>b", "b"),
        ("<object data='x.swf'><form><h1></object>b", "b"),
        ("<marquee><button><div></marquee>b", "b"),
    ]);
}

/// A formatting element's end tag past a form still open, with no special element between, runs a browser's
/// formatting algorithm on the form: it moves what is open in the form into a copy of the formatting element, and its
/// next round closes it all, so the form ends at its end tag. Chromium shows what follows.
#[test]
fn a_formatting_elements_end_tag_past_a_form_closes_what_it_holds() {
    shows(&[
        ("<b><form><span>a</b></form>b<p>c</p>d", "<b>b<p>c</p>d"),
        ("<i><form><ruby></i></form>a", "<i>a"),
        ("<font><form></font><form></form>a", "<font>a"),
        ("<table><tr><td><b><form><span>a</b></form>b</td></tr></table>", "<table><tr><td><b>b</td></tr></table>"),
        // A special element between: the algorithm moves that one, and the form stays as it was in it.
        ("<em><pre><form></em></pre>a", "<em><pre></pre>a"),
    ]);
    // Something special open in the form: where it ends is past telling, and it keeps to its end tag, though Chromium
    // shows nothing past it.
    shows(&[("<b><form><div>a</b></form>b", "<b>b")]);
}

/// Where a browser forgets the form because its end tag doesn't reach it, or what is open in it is past telling, where
/// the rest ends turns on elements the sanitizer doesn't follow, the form's ancestors among them. It keeps to the end
/// tag then, though Chromium shows less: what it shows is in the comment.
#[test]
fn a_form_keeps_to_its_end_tag_where_a_browser_forgets_it() {
    shows(&[
        // Nothing: the <table> stands between the end tag and the form, and Chromium leaves the rest in the form.
        ("<form><table></form></table>after", "</table>after"),
        ("<form><object><form>x</form>y</object>z</form>w", "w"),
        ("<form><select></form>y</select>z", "yz"),
        // Nothing: the <b> a browser opens again holds the rest.
        ("<form><p><b>x</p>y<form>z</form>w</form>v", "v"),
    ]);
    // So does a form, button or select holding more open than the sanitizer keeps track of.
    shows(&[(&format!("<button>{}</button>after", "<table>".repeat(300)), "after")]);
    shows(&[(&format!("<form>{}<form></form>a</form>b", "<div>".repeat(300)), "b")]);
}

/// Behind a `<template>`, `<table>`, `<object>`, `<marquee>`, a select in a button, or an `<svg>`'s or `<math>`'s
/// element HTML is read in, the same tag nests, and the end tag doesn't reach the outer one. In an `<svg>` or `<math>`
/// the tag is theirs, and their end tags close it.
#[test]
fn a_form_button_or_select_nests_behind_a_wall() {
    shows(&[
        ("<form><template><form>x</form>y</template>z</form>w", "w"),
        ("<form><template></form>x</template>y</form>w", "w"),
        ("<form><template><form>x<div></form>y</template>z</form>w", "w"),
        ("<form><template><form><table></form>x</table>y</form>z</template>w</form>v", "v"),
        ("<button><template><button>x</button>y</template>z</button>w", "w"),
        ("<button><template></button>x</template>y</button>w", "w"),
        ("<select><template><select>x</select>y</template>z</select>w", "w"),
        ("<button><table><button>x</button>y</table>z</button>w", "w"),
        ("<button><table><tr><td><button>x</button>y</button>z</td></tr></table>w</button>v", "v"),
        ("<button><table></button></table>after</button>x", "x"),
        ("<button><table><template></table>x</template>y</table>z</button>w", "w"),
        ("<button><object><button>x</button>y</object>z</button>w", "w"),
        ("<button><object></button></object>after</button>x", "x"),
        ("<button><object><table></object>x</table>y</object>z</button>w", "w"),
        ("<button><marquee><button>x</button>y</marquee>z</button>w", "w"),
        ("<select><table><select>x</select>y</table>z</select>w", "w"),
        ("<select><table></select>x</table>y</select>z", "z"),
        ("<select><object><select>x</select>y</object>z</select>w", "w"),
        ("<select><object><input>x</object>y</select>z", "z"),
        // A select shows none of what it holds but its options, and a button's end tag doesn't reach past one.
        ("<button><select></button>after", ""),
        ("<button><select><button>x</button>y", ""),
        ("<button><select></select>after</button>x", "x"),
        ("<button><select><option>o</select>x</button>y", "y"),
        ("<select><button><select>x", "x"),
        // In an <svg> or <math>.
        ("<button><svg><button></button>x</svg>y</button>z", "z"),
        ("<button><svg><button>x</svg>y</button>z", "z"),
        ("<form><svg><form></form>x</svg>y</form>z", "z"),
        ("<select><svg><select></select>x</svg>y</select>z", "z"),
        ("<select><svg><input>after", ""),
        ("<button><svg></button>after", "after"),
        ("<select><svg></select>after", "after"),
        ("<button><svg><foreignObject></button>after</foreignObject></svg>x</button>y", "y"),
        ("<button><svg><foreignObject><button>x</button>y</foreignObject></svg>z</button>w", "w"),
        ("<button><svg><desc></button>x</desc>y</svg>z</button>w", "w"),
        ("<button><math><mtext></button>x</mtext>y</math>z</button>w", "w"),
        ("<button><math><mi><button>x</button>y</mi>z</math>w</button>v", "v"),
        ("<select><svg><foreignObject><select>x</select>y</foreignObject></svg>z</select>w", "w"),
        ("<select><svg><foreignObject><input>x</foreignObject></svg>y</select>z", "z"),
        // Only an <svg>'s <title> is one, and only a <math>'s <mi>.
        ("<button><svg><mi></button>after", "after"),
        ("<button><math><title></button>after", "after"),
    ]);
}

/// The frame runs no script, so a browser shows what a `<noscript>` holds, and the sanitizer unwraps it.
#[test]
fn a_noscript_shows_what_it_holds() {
    shows(&[
        ("<noscript><p>n</p></noscript>after", "<p>n</p>after"),
        ("<p>a<noscript>n</noscript>b</p>", "<p>anb</p>"),
        ("<noscript><noscript>a</noscript>b</noscript>c", "abc"),
        ("<noscript title=t><b>n</b></noscript>", "<b>n</b>"),
        // Through the same allowlist.
        ("<noscript><form action='https://e.example.test/'><input name=p>f</form>n</noscript>", "n"),
        (
            "<noscript><style>p{color:red}</style><iframe src='https://e.example.test/'></iframe>n</noscript>",
            "<style>p{color:red}</style>n",
        ),
        // It holds markup, so its end tag in a value ends nothing.
        (
            "<noscript><p title=\"</noscript><img src=x onerror=alert(1)>\"></p></noscript>",
            "<p title=\"&lt;/noscript&gt;&lt;img src=x onerror=alert(1)&gt;\"></p>",
        ),
        // Unwrapped, one would lose what may hide it, so it stays dropped.
        ("<noscript hidden><p>n</p></noscript>after", "after"),
        ("<noscript style='color:red'><p>n</p></noscript>after", "after"),
    ]);
    holds(&[(
        "<noscript><script>alert(1)</script><img src=x onerror=alert(1)><a href='javascript:alert(1)'>x</a></noscript>",
        false,
        true,
        "<img/><a>x</a>",
        [0, 1, 0],
    )]);
}

/// A browser runs no applet, and shows an `<applet>` as an element it doesn't know: all it holds shows, and the
/// sanitizer unwraps it. Chromium shows the text of each written here.
#[test]
fn an_applet_shows_what_it_holds() {
    shows(&[
        ("<applet code='x.class' width=1 height=1><param name=a value=b><p>fb</p></applet>z", "<p>fb</p>z"),
        ("<applet><applet>a</applet>b</applet>c", "abc"),
        ("<div><applet>a</div>b", "<div>a</div>b"),
        // Through the same allowlist.
        ("<applet>a<script>x</script><iframe src='https://e.example.test/'></iframe>b</applet>c", "abc"),
        // Unwrapped, one would lose what may hide it, so it stays dropped.
        ("<applet hidden>a</applet>b", "b"),
        ("<applet style='display:none'>a</applet>b", "b"),
    ]);
    holds(&[(
        "<applet><img src=x onerror=alert(1)><a href='javascript:alert(1)'>x</a></applet>",
        false,
        true,
        "<img/><a>x</a>",
        [0, 1, 0],
    )]);
}

/// The frame's policy loads no object, so a browser shows an `<object>`'s fallback in its place, and the sanitizer
/// unwraps it. Chromium shows the fallback of each unwrapped here.
#[test]
fn an_objects_fallback_shows_where_a_browser_shows_it() {
    shows(&[
        ("<object data='x'><p>o</p></object>after", "<p>o</p>after"),
        ("<object><p>no data</p></object>after", "<p>no data</p>after"),
        (
            "<object data='https://e.example.test/x.swf' type='application/x-shockwave-flash'>\
             <param name=movie value=x.swf><embed src=x.swf><p>fb</p></object>after",
            "<p>fb</p>after",
        ),
        ("<object data='cid:part1'>fb</object>z", "fbz"),
        ("<object data='javascript:alert(1)'>fb</object>z", "fbz"),
        ("<object data=' DATA:text/html,x'>fb</object>z", "fbz"),
        ("<object data='blob:x'>fb</object>z", "fbz"),
        ("<object data='?x'>fb</object>z", "fbz"),
        ("<object data=''>fb</object>z", "fbz"),
        ("<object classid='clsid:D27CDB6E-AE6D-11cf-96B8-444553540000'>fb</object>z", "fbz"),
        ("<object data=x><object data=y>inner</object>outer</object>z", "innerouterz"),
        ("<object data=x><object type=image/png>inner</object>outer</object>z", "outerz"),
        ("<object data=x><p>fb", "<p>fb"),
        // Through the same allowlist.
        ("<object data=x><iframe src='https://e.example.test/'></iframe><script>alert(1)</script>fb</object>z", "fbz"),
        ("<object data=x><form action='https://e.example.test/'><button>go</button></form>fb</object>z", "fbz"),
        // Whatever the scheme: the policy loads nothing from any.
        ("<object data='file:///x'>fb</object>z", "fbz"),
        ("<object data='ftp://e.example.test/x'>fb</object>z", "fbz"),
        ("<object data='mailto:ada@example.test'>fb</object>z", "fbz"),
        ("<object data='unknown-scheme:x'>fb</object>z", "fbz"),
        // An image's too, wherever it is, and one of a type Chromium doesn't show as an image where it names none.
        ("<object type='IMAGE/GIF' data='https://e.example.test/x.gif'>fb</object>z", "fbz"),
        ("<object type='image/png' data='x.png'>fb</object>z", "fbz"),
        (
            "<object type='image/png' data='data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8\
             z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg=='>fb</object>z",
            "fbz",
        ),
        ("<object type='image/png' data='file:///x.png'>fb</object>z", "fbz"),
        ("<object type='image/png' data='about:blank'>fb</object>z", "fbz"),
        ("<object type='image/svg+xml'>fb</object>z", "fbz"),
        ("<object type='image/svg+xml' data='x.svg'>fb</object>z", "fbz"),
        ("<object type='image/tiff'>fb</object>z", "fbz"),
        ("<object type=' image/png'>fb</object>z", "fbz"),
        ("<object type='image/png '>fb</object>z", "fbz"),
    ]);
    // An image of nothing shows in the place of an object of an image type that names nothing to load, and an about:
    // page in a frame of its own. The sanitizer keeps an object dropped, too, at the document's own address with a
    // fragment. Unwrapped, an object would lose what may hide it.
    shows(&[
        ("<object type='image/png'>fb</object>z", "z"),
        ("<object type='IMAGE/JPEG' data=''>fb</object>z", "z"),
        ("<object type='image/webp' data=' '>fb</object>z", "z"),
        ("<object type='image/png;q=1'>fb</object>z", "z"),
        ("<object type=image/png><object data=y>inner</object>outer</object>z", "z"),
        ("<object data='about:blank'>fb</object>z", "z"),
        ("<object data=' ABOUT:blank'>fb</object>z", "z"),
        ("<object type='text/html' data='about:srcdoc'>fb</object>z", "z"),
        ("<object data='#x'>fb</object>z", "z"),
        ("<object data='x' hidden>fb</object>z", "z"),
        ("<object data='x' style='display:none'>fb</object>z", "z"),
        ("<object type='image/png' data='x' hidden>fb</object>z", "z"),
    ]);
}

/// A browser shows what an `<xml>` holds, as any element's. The sanitizer drops a closed one, an Office document's
/// settings that show as stray words, but one left unclosed holds the rest of the message, which shows: what it holds
/// is written as it comes, and taken back at its end tag.
#[test]
fn an_xml_left_unclosed_shows_the_rest_of_the_message() {
    shows(&[
        ("<xml>abc", "abc"),
        ("<xml>a<xml>b</xml>c", "abc"),
        ("<xml>a<xml hidden>b</xml>c", "ac"),
        ("<xml><blockquote>q</blockquote>", "<blockquote>q</blockquote>"),
        // Raw text holds the end tag.
        ("<xml>a<script>x</xml></script>b", "ab"),
        // Closed, by the count of its tag, it is dropped with all it holds.
        ("<xml>abc</xml>def", "def"),
        ("<xml><o:p>96</o:p></xml>def", "def"),
        ("<xml>a<xml>b</xml>c</xml>d", "d"),
        ("<xml>a<div></xml>b", "b"),
        ("<xml>a<svg></xml>b", "b"),
        ("<xml><style>p{color:red}</style>a</xml>b", "b"),
        ("<xml><form>f</xml>b", "b"),
        // Unwrapped, one would lose what may hide it, so it stays dropped.
        ("<xml hidden>abc", ""),
        ("<xml style='display:none'>abc", ""),
    ]);
    // What it held is taken back with what it counted, and the fold it opened.
    let folded = |before: &str, quoted: &str| format!("{before}{FOLD_OPEN}{quoted}{FOLD_CLOSE}");
    let held = "<xml><img src='https://e.example.test/x.png'><a href=javascript:x>l</a>\
                <p style='background:url(https://e.example.test/b.png)'>p</p>";
    holds(&[
        (&format!("{held}</xml>after"), false, true, "after", [0, 0, 0]),
        (&format!("{held}after"), false, true, "<img/><a>l</a><p>p</p>after", [1, 1, 1]),
        ("<p>a</p><xml><blockquote>q</blockquote></xml>b", false, true, "<p>a</p>b", [0, 0, 0]),
        (
            "<p>a</p><xml><blockquote>q</blockquote>b",
            false,
            true,
            &folded("<p>a</p>", "<blockquote>q</blockquote>b"),
            [0, 0, 0],
        ),
    ]);
}

/// A browser breaks out of an `<svg>` or `<math>` at a paragraph, a table, a line break, text in bold and the like,
/// and shows that HTML and what follows it. Chromium shows what each writes here once its svgs and maths are taken
/// out.
#[test]
fn html_breaks_out_of_an_svg_or_math() {
    shows(&[
        ("<svg><p>x</p></svg>after", "<p>x</p>after"),
        ("<math><div>x</div></math>after", "<div>x</div>after"),
        ("<svg>hidden<b>x</b>after", "<b>x</b>after"),
        ("<svg><g><p>x", "<p>x"),
        ("<svg><svg><p>x</p></svg>y</svg>z", "<p>x</p>yz"),
        ("<svg><math><p>x</p>", "<p>x</p>"),
        ("<svg><desc></desc><p>x</p>", "<p>x</p>"),
        ("<svg><head>x", "x"),
        ("<svg><table><tr><td>x</td></tr></table>y", "<table><tr><td>x</td></tr></table>y"),
        ("<math><mtext>t</mtext><b>x</b>", "<b>x</b>"),
        // A <font> breaks out with a color, face or size.
        ("<svg><font color=red>x</font>after", "<font color=\"red\">x</font>after"),
        ("<svg><FONT SIZE=3>x</font>after", "<font size=\"3\">x</font>after"),
        ("<svg><font>x</font>after", ""),
        // So does a </p> or </br>: a browser reads the one as <p></p>, the other as <br>.
        ("<svg></p>x", "</p>x"),
        ("<svg></br>x", "<br/>x"),
        // An <annotation-xml> that isn't an integration point is closed with the <math>.
        ("<math><annotation-xml><svg><p>x</p></svg></annotation-xml></math>z", "<p>x</p>z"),
        // Raw text again, as HTML's.
        ("<svg><p><style>p{color:red}</style>x", "<p><style>p{color:red}</style>x"),
        ("<svg><style><img src=x onerror=alert(1)></style></svg>", "<img/>"),
        ("<svg></p><style><a id=\"</style><img src=1 onerror=alert(1)>\">", "</p><img/>\"&gt;"),
        // In a dropped form, button or select, the HTML is theirs, and their end tag ends them.
        ("<form><svg><p>hi</p></form>after", "after"),
        ("<form><svg><b>x</b></svg></form>after", "after"),
        ("<button><svg><p>hi</p></button>after", "after"),
        ("<button><svg></p></button>after", "after"),
        ("<select><svg><p>p</p></select>after", "after"),
    ]);
    // In an integration point the HTML is the svg's or math's. Chromium shows nothing of either here but what follows
    // the end tag.
    shows(&[
        ("<svg><foreignObject><p>x</p></foreignObject></svg>after", "after"),
        ("<svg><title><p>x</p></title></svg>z", "z"),
        ("<math><mi><p>x</p></mi></math>after", "after"),
        ("<math><annotation-xml encoding=text/html><p>x</p></annotation-xml></math>z", "z"),
        ("<button><svg><foreignObject><svg><p>x</button>after", ""),
        // The <p> breaks out of the inner <svg> into the <foreignObject>, and the outer </svg> ends the outer.
        ("<svg><foreignObject><svg><p>x</p></svg>y</foreignObject></svg>z", "yz"),
    ]);
    holds(&[
        ("<math><b><a href='javascript:alert(1)'>x</a></b>", false, true, "<b><a>x</a></b>", [0, 1, 0]),
        ("<svg><img src='https://e.example.test/x.png' onerror=alert(1)>", false, true, "<img/>", [1, 0, 0]),
    ]);
}

/// In an `<svg>`'s or `<math>`'s element that holds HTML, its integration point, a browser reads that HTML by a body's
/// rules: an end tag there closes what is open in the HTML, an `<svg>` or `<math>` opened in it among that, and reaches
/// no further than the integration point. Chromium shows what each writes here once its svgs and maths are taken out.
#[test]
fn html_in_an_svgs_or_maths_integration_point_is_read_as_a_browser_reads_it() {
    shows(&[
        // The HTML's end tag closes an <svg> or <math> opened in it, and the root's end tag ends the root.
        ("<svg><foreignObject><div><svg></div></foreignObject></svg>after", "after"),
        ("<svg><desc><span><svg><g></span></desc></svg>after", "after"),
        ("<math><mi><span><math></span></mi></math>after", "after"),
        ("<math><annotation-xml encoding=text/html><div><math></div></annotation-xml></math>after", "after"),
        ("<div><svg><foreignObject><div><svg></div></foreignObject></svg>after</div>z", "<div>after</div>z"),
        (
            "<svg><foreignObject><svg><foreignObject><div></div></foreignObject></svg></foreignObject></svg>after",
            "after",
        ),
        ("<svg><foreignObject><math></math></foreignObject></svg>after", "after"),
        ("<svg><foreignObject><svg/></foreignObject></svg>after", "after"),
        // HTML breaks out of an <svg> opened in it to the HTML around it, not past the root.
        ("<svg><foreignObject><svg><b>x</b></foreignObject></svg>after", "after"),
        // What a body closes by itself, and an end tag that closes nothing.
        ("<svg><foreignObject><ul><li>a<li>b</ul></foreignObject></svg>after", "after"),
        ("<svg><foreignObject><p>a<hr></foreignObject></svg>after", "after"),
        ("<svg><desc><p>a<hr></desc></svg>after", "after"),
        ("<math><mi><p>a<hr></mi></math>after", "after"),
        ("<svg><foreignObject><button>a<button>b</button></foreignObject></svg>after", "after"),
        ("<svg><foreignObject><select><div>a</select></foreignObject></svg>after", "after"),
        ("<svg><foreignObject><div></p></div></foreignObject></svg>after", "after"),
        ("<svg><foreignObject></p></foreignObject></svg>after", "after"),
        ("<svg><foreignObject><table><tr><td><svg></td></tr></table></foreignObject></svg>after", "after"),
        // Read back from an element of a <math>'s, the end tag has no <svg>'s case, and closes no <foreignObject>.
        ("<svg><foreignObject><math></foreignObject></svg>after", "after"),
        ("<svg><foreignObject><math></foreignObject></math></foreignObject></svg>after", "after"),
        // Raw text holds the end tags, as HTML's: a CDATA section only where an element of theirs is open last.
        ("<svg><foreignObject><style></foreignObject></svg>after</style></foreignObject></svg>z", "z"),
        ("<svg><foreignObject><div><style></div></foreignObject></svg>after</style></div></foreignObject></svg>z", "z"),
        ("<svg><foreignObject><textarea></foreignObject></svg>a</textarea></foreignObject></svg>z", "z"),
        ("<svg><foreignObject><![CDATA[</foreignObject></svg>a]]></foreignObject></svg>z", "z"),
        ("<svg><foreignObject><div><![CDATA[</div></foreignObject></svg>a]]></div></foreignObject></svg>z", "z"),
    ]);
    // HTML left open holds what follows, the root's end tag and all, as a special element stops it. Chromium shows
    // none of it, in an element of an svg's or math's.
    shows(&[
        ("<svg><foreignObject><div></foreignObject></svg>after", ""),
        ("<svg><foreignObject><div/></foreignObject></svg>after", ""),
        ("<svg><foreignObject><p>a</foreignObject></svg>after", ""),
        ("<svg><desc><div></desc></svg>after", ""),
        ("<math><mo><p>x</math>after", ""),
        ("<svg><foreignObject><svg><foreignObject><div></foreignObject></svg></foreignObject></svg>after", ""),
        ("<div><svg><foreignObject><span>a</div>after", "<div>"),
    ]);
    // A cell's end tag reaches past an integration point to the cell, and closes the root with it, but where a table
    // or template of the HTML's stands between; so does a cell's start tag, read as HTML.
    shows(&[
        (
            "<table><tr><td><svg><foreignObject><div>a</td><td>b</td></tr></table>c",
            "<table><tr><td></td><td>b</td></tr></table>c",
        ),
        ("<table><tr><td><svg><foreignObject>a<td>b</td></tr></table>c", "<table><tr><td><td>b</td></tr></table>c"),
        (
            "<table><tr><td><svg><foreignObject><table><tr><td>a</td></tr></table>x</foreignObject></svg>y</td>\
             <td>b</td></tr></table>c",
            "<table><tr><td>y</td><td>b</td></tr></table>c",
        ),
        (
            "<table><tr><td><svg><foreignObject><table><tr><td>a</td><td>b</td></tr></table></foreignObject></svg>y\
             </td></tr></table>c",
            "<table><tr><td>y</td></tr></table>c",
        ),
        ("<svg><foreignObject><template></foreignObject></svg>a</template></foreignObject></svg>z", "z"),
        (
            "<table><tr><td><svg><foreignObject><template><td>a</td></template>b</td><td>c</td></tr></table>d",
            "<table><tr><td></td><td>c</td></tr></table>d",
        ),
    ]);
    // Past what the sanitizer keeps track of, the root ends at its end tag by the count, which an `<svg/>` read as HTML
    // in it, closed at once, never raised.
    let deep = |inside: &str| {
        format!(
            "<svg><foreignObject>{inside}{}{}</foreignObject></svg>after",
            "<span>".repeat(260),
            "</span>".repeat(260)
        )
    };
    shows(&[(&deep(""), "after"), (&deep("<svg/>"), "after"), (&deep("<math/>"), "after")]);
}

#[test]
fn safe_content_is_kept() {
    holds(&[
        ("<p>Hi <b>bold</b> <i>it</i></p>", false, true, "<p>Hi <b>bold</b> <i>it</i></p>", [0, 0, 0]),
        (
            "<a href='https://example.com'>link</a>",
            false,
            true,
            "<a href=\"https://example.com\" rel=\"noopener noreferrer nofollow\" target=\"_blank\">link</a>",
            [0, 0, 0],
        ),
        ("<ul><li>a</li></ul>", false, true, "<ul><li>a</li></ul>", [0, 0, 0]),
        (
            "<table><tr><td colspan='2'>c</td></tr></table>",
            false,
            true,
            "<table><tr><td colspan=\"2\">c</td></tr></table>",
            [0, 0, 0],
        ),
        ("<div><div>nested</div></div>", false, true, "<div><div>nested</div></div>", [0, 0, 0]),
        ("<br><hr><wbr><col>", false, true, "<br/><hr/><wbr/><col/>", [0, 0, 0]),
        // A </br> is a second line break; a void tag's other end tags are nothing.
        ("<br></br><img></img>", false, true, "<br/><br/><img/>", [0, 0, 0]),
        (
            "<details open><summary>s</summary>d</details>",
            false,
            true,
            "<details><summary>s</summary>d</details>",
            [0, 0, 0],
        ),
        ("<time datetime='2026-11-02'>t</time>", false, true, "<time datetime=\"2026-11-02\">t</time>", [0, 0, 0]),
        ("<ol start='3'><li>x</li></ol>", false, true, "<ol start=\"3\"><li>x</li></ol>", [0, 0, 0]),
        ("<pre>  a\n  b</pre>", false, true, "<pre>  a\n  b</pre>", [0, 0, 0]),
        ("<P ALIGN=CENTER>x</P>", false, true, "<p align=\"CENTER\">x</p>", [0, 0, 0]),
        ("<blink>x</blink><marquee>y</marquee>", false, true, "xy", [0, 0, 0]),
        ("<xmp><b>x</b></xmp>", false, true, "&lt;b&gt;x&lt;/b&gt;", [0, 0, 0]),
        ("<plaintext><b>x</b>", false, true, "&lt;b&gt;x&lt;/b&gt;", [0, 0, 0]),
    ]);
}

#[test]
fn every_value_and_text_is_escaped() {
    holds(&[
        (
            "<p>x &amp; y &lt; z &gt; w \"q\" 'a'</p>",
            false,
            true,
            "<p>x &amp; y &lt; z &gt; w \"q\" 'a'</p>",
            [0, 0, 0],
        ),
        (
            "<p title='a \"b\" &amp; c&lt;d&gt;'>x</p>",
            false,
            true,
            "<p title=\"a &quot;b&quot; &amp; c&lt;d&gt;\">x</p>",
            [0, 0, 0],
        ),
        ("<p title=\"it's\">x</p>", false, true, "<p title=\"it&#x27;s\">x</p>", [0, 0, 0]),
        ("x < y > z", false, true, "x &lt; y &gt; z", [0, 0, 0]),
        ("<<<>>>", false, true, "&lt;&lt;&lt;&gt;&gt;&gt;", [0, 0, 0]),
        ("a &notit; b &amp c &#169; &#x41;", false, true, "a \u{ac}it; b &amp; c \u{a9} A", [0, 0, 0]),
        (
            "<div title='\"></div><img src=x onerror=alert(1)>'>hi</div>",
            false,
            true,
            "<div title=\"&quot;&gt;&lt;/div&gt;&lt;img src=x onerror=alert(1)&gt;\">hi</div>",
            [0, 0, 0],
        ),
    ]);
}

#[test]
fn attributes_keep_to_the_allowlist() {
    holds(&[
        (
            "<a title='t' href='https://example.test/' onclick='x'>c</a>",
            false,
            true,
            "<a title=\"t\" href=\"https://example.test/\" rel=\"noopener noreferrer nofollow\" target=\"_blank\">c</a>",
            [0, 0, 0],
        ),
        (
            "<p style='color:red;position:fixed' align='center' dir='rtl'>x</p>",
            false,
            true,
            "<p style=\"color:red\" align=\"center\" dir=\"rtl\">x</p>",
            [0, 0, 0],
        ),
        (
            "<font color='red' face='Georgia, serif' size='3' point-size='9'>f</font>",
            false,
            true,
            "<font color=\"red\" face=\"Georgia, serif\" size=\"3\">f</font>",
            [0, 0, 0],
        ),
        // A table-built mail's own colours and spacing: a dark band under white text, no gaps, no border.
        (
            "<table bgcolor='#1f3a5f' border=0 cellpadding=0 cellspacing=0 background='http://evil/o.gif'>\
             <tr bgcolor=navy><td bgcolor='#fff' cellpadding=4>x</td></tr></table>",
            false,
            true,
            "<table bgcolor=\"#1f3a5f\" border=\"0\" cellpadding=\"0\" cellspacing=\"0\">\
             <tr bgcolor=\"navy\"><td bgcolor=\"#fff\">x</td></tr></table>",
            [0, 0, 0],
        ),
        // Only where a browser reads each: a paragraph has no bgcolor, a link no border.
        (
            "<p bgcolor=red>x</p><a href='https://example.test/' border=0>y</a>",
            false,
            true,
            "<p>x</p><a href=\"https://example.test/\" rel=\"noopener noreferrer nofollow\" target=\"_blank\">y</a>",
            [0, 0, 0],
        ),
        ("<td bgcolor='expression(alert(1))'>x</td>", false, true, "<td>x</td>", [0, 0, 0]),
        (
            "<img alt='logo' border='0' src='https://example.test/a.png'>",
            true,
            true,
            "<img alt=\"logo\" border=\"0\" src=\"https://example.test/a.png\"/>",
            [0, 0, 0],
        ),
        ("<font color='expression(alert(1))'>x</font>", false, true, "<font>x</font>", [0, 0, 0]),
        ("<p title='/* x */'>y</p>", false, true, "<p>y</p>", [0, 0, 0]),
        (
            "<td background='http://evil/o.gif' colspan=2 rowspan=3>x</td>",
            false,
            true,
            "<td colspan=\"2\" rowspan=\"3\">x</td>",
            [0, 0, 0],
        ),
        ("<p class='c' id='i' data-x='y'>z</p>", false, true, "<p>z</p>", [0, 0, 0]),
    ]);
    let long_title = format!("<p title='{}'>y</p>", "a".repeat(2049));
    assert_eq!(sanitize(&long_title, false, true).html, "<p>y</p>");
    let kept_title = format!("<p title='{}'>y</p>", "a".repeat(2048));
    assert_eq!(sanitize(&kept_title, false, true).html, format!("<p title=\"{}\">y</p>", "a".repeat(2048)));
    // A style attribute past twice the CSS sanitizer's own cap is dropped before it is read.
    let long_style = format!("<p style='{}'>x</p>", "color:red;".repeat(900));
    assert_eq!(sanitize(&long_style, false, true).html, "<p>x</p>");
}

#[test]
fn a_link_keeps_only_the_schemes_kept_and_counts_the_rest() {
    let kept = |href: &str| format!("<a href=\"{href}\" rel=\"noopener noreferrer nofollow\" target=\"_blank\">m</a>");
    holds(&[
        ("<a href='mailto:ada@example.test'>m</a>", false, true, &kept("mailto:ada@example.test"), [0, 0, 0]),
        ("<a href='cid:x'>m</a>", false, true, &kept("cid:x"), [0, 0, 0]),
        ("<a href=' HTTPS://example.test/'>m</a>", false, true, &kept(" HTTPS://example.test/"), [0, 0, 0]),
        ("<a href='//evil.example.test/'>m</a>", false, true, "<a>m</a>", [0, 1, 0]),
        ("<a href=''>m</a>", false, true, "<a>m</a>", [0, 1, 0]),
        ("<a href>m</a>", false, true, "<a>m</a>", [0, 1, 0]),
        ("<a>m</a>", false, true, "<a>m</a>", [0, 0, 0]),
        ("<a href='java\tscript:alert(1)'>m</a>", false, true, "<a>m</a>", [0, 1, 0]),
        ("<a href='&#106;avascript:alert(1)'>m</a>", false, true, "<a>m</a>", [0, 1, 0]),
        ("<a href='vbscript:x'>m</a>", false, true, "<a>m</a>", [0, 1, 0]),
        ("<a href='data:text/html,x'>m</a>", false, true, "<a>m</a>", [0, 1, 0]),
        // The controls a scheme could hide behind are read past, and the URL is written as it came.
        ("<a href='\u{1}https://example.test/'>m</a>", false, true, &kept("\u{1}https://example.test/"), [0, 0, 0]),
    ]);
}

#[test]
fn an_image_loads_only_when_the_person_asks() {
    holds(&[
        (
            "<img src='data:image/png;base64,iVBOR' alt='ok'>",
            true,
            true,
            "<img src=\"data:image/png;base64,iVBOR\" alt=\"ok\"/>",
            [0, 0, 0],
        ),
        ("<img src='data:image/png;base64,iVBOR' alt='ok'>", false, true, "<img alt=\"ok\"/>", [1, 0, 0]),
        ("<img src='https://e.example.test/a.png' alt='a'>", false, true, "<img alt=\"a\"/>", [1, 0, 0]),
        (
            "<img src='https://e.example.test/a.png' alt='a'>",
            true,
            true,
            "<img src=\"https://e.example.test/a.png\" alt=\"a\"/>",
            [0, 0, 0],
        ),
        ("<img src='cid:part1@example.test'>", false, true, "<img/>", [1, 0, 0]),
        ("<img src='cid:part1@example.test'>", true, true, "<img src=\"cid:part1@example.test\"/>", [0, 0, 0]),
        (
            "<img src='  HTTPS://e.example.test/a.png'>",
            true,
            true,
            "<img src=\"  HTTPS://e.example.test/a.png\"/>",
            [0, 0, 0],
        ),
        ("<img src='javascript:alert(1)'>", true, true, "<img/>", [0, 0, 0]),
        ("<img src='//e.example.test/a.png'>", true, true, "<img/>", [0, 0, 0]),
        ("<img src='mailto:ada@example.test'>", true, true, "<img/>", [0, 0, 0]),
        ("<img src='data:image/svg+xml;base64,PHN2Zz4='>", true, true, "<img/>", [0, 0, 0]),
        ("<img srcset='https://e.example.test/a.png 1x' src='cid:a'>", true, true, "<img src=\"cid:a\"/>", [0, 0, 0]),
        (
            "<p style='background:url(https://t.example.test/b.png)'>x</p>",
            true,
            true,
            "<p style=\"background:url(&quot;https://t.example.test/b.png&quot;)\">x</p>",
            [0, 0, 0],
        ),
        ("<p style='background:url(https://t.example.test/b.png)'>x</p>", false, true, "<p>x</p>", [0, 0, 1]),
    ]);
}

#[test]
fn a_style_sheet_is_written_sanitized() {
    holds(&[
        ("<style>p{color:red}</style>after", false, true, "<style>p{color:red}</style>after", [0, 0, 0]),
        ("<style>body{background:url(https://tracker.example.test/bg.png)}</style>v", false, true, "v", [0, 0, 1]),
        (
            "<style>body{background:url(https://tracker.example.test/bg.png)}</style>v",
            true,
            true,
            "<style>body{background:url(\"https://tracker.example.test/bg.png\")}</style>v",
            [0, 0, 0],
        ),
        // A sheet never closed is written at the end, so it takes nothing with it.
        ("<style>p{color:red}", false, true, "<style>p{color:red}</style>", [0, 0, 0]),
        (
            "<style>p{color:red}</style><style>q{color:blue}</style>",
            false,
            true,
            "<style>p{color:red}</style><style>q{color:blue}</style>",
            [0, 0, 0],
        ),
        ("<style>p{font-family:'</style>'}</style>x", false, true, "'}x", [0, 0, 0]),
    ]);
}

#[test]
fn a_comment_goes_with_all_it_holds() {
    holds(&[
        ("<p>a<!-- hidden -->b</p>", false, true, "<p>ab</p>", [0, 0, 0]),
        ("<!--<script>alert(1)</script>-->x", false, true, "x", [0, 0, 0]),
        ("<!--[if mso]><img src='https://e.example.test/t.gif'><![endif]-->x", false, true, "x", [0, 0, 0]),
        ("<p>hi</p><!-- <blockquote>quoted</blockquote> -->", false, true, "<p>hi</p>", [0, 0, 0]),
        ("<!-->x", false, true, "x", [0, 0, 0]),
        ("<!--->x", false, true, "x", [0, 0, 0]),
        ("<!-- a --!>x", false, true, "x", [0, 0, 0]),
        ("<!-- never closed <p>x</p>", false, true, "", [0, 0, 0]),
        ("<! bogus>x", false, true, "x", [0, 0, 0]),
        ("<?xml version='1.0'?>x", false, true, "x", [0, 0, 0]),
        ("</ x>y", false, true, "y", [0, 0, 0]),
        ("<p title=\"<!--\">x</p>-->", false, true, "<p title=\"&lt;!--\">x</p>--&gt;", [0, 0, 0]),
    ]);
}

/// A browser reads a `</br>` as a `<br>`, wherever it stands: in the body, at the end of a head, and out of an `<svg>`.
/// Chromium shows a line break in each written here.
#[test]
fn an_end_tag_of_br_is_a_line_break() {
    shows(&[
        ("<p>a</br>b</p>", "<p>a<br/>b</p>"),
        ("<p>a</br class=x>b", "<p>a<br/>b"),
        ("<head></br>x", "<br/>x"),
        ("<head><title>t</title></br>x", "<br/>x"),
        ("<svg><g></br>x", "<br/>x"),
        // In a template a head holds, it is the template's, and dropped with it.
        ("<head><template></br></template>x", "x"),
        // In a dropped element, it is that element's.
        ("<form>a</br>b</form>c", "c"),
    ]);
}

#[test]
fn what_never_ends_is_left_for_the_browser_to_close() {
    holds(&[
        ("<p><b>unclosed", false, true, "<p><b>unclosed", [0, 0, 0]),
        ("<a href=", false, true, "", [0, 0, 0]),
        ("<p>x<b", false, true, "<p>x", [0, 0, 0]),
        ("<p>x<", false, true, "<p>x&lt;", [0, 0, 0]),
        ("</x></y>", false, true, "", [0, 0, 0]),
        ("", false, true, "", [0, 0, 0]),
    ]);
}

#[test]
fn the_quoted_reply_folds_when_something_comes_before_it() {
    let folded = |before: &str, quoted: &str| format!("{before}{FOLD_OPEN}{quoted}{FOLD_CLOSE}");
    holds(&[
        (
            "<p>Thanks!</p><blockquote>quoted</blockquote>",
            false,
            true,
            &folded("<p>Thanks!</p>", "<blockquote>quoted</blockquote>"),
            [0, 0, 0],
        ),
        (
            "<p>Thanks!</p><blockquote>quoted</blockquote>",
            false,
            false,
            "<p>Thanks!</p><blockquote>quoted</blockquote>",
            [0, 0, 0],
        ),
        ("<blockquote>all quote</blockquote>", false, true, "<blockquote>all quote</blockquote>", [0, 0, 0]),
        ("  \n <blockquote>all quote</blockquote>", false, true, "  \n <blockquote>all quote</blockquote>", [0, 0, 0]),
        (
            "<p>a</p><blockquote>q1<blockquote>q2</blockquote></blockquote><p>after</p><blockquote>q3</blockquote>",
            false,
            true,
            &folded(
                "<p>a</p>",
                "<blockquote>q1<blockquote>q2</blockquote></blockquote><p>after</p><blockquote>q3</blockquote>",
            ),
            [0, 0, 0],
        ),
        (
            "<blockquote>q</blockquote>text<blockquote>q2</blockquote>",
            false,
            true,
            &folded("<blockquote>q</blockquote>text", "<blockquote>q2</blockquote>"),
            [0, 0, 0],
        ),
        (
            "hi</blockquote><blockquote>q</blockquote>",
            false,
            true,
            &folded("hi</blockquote>", "<blockquote>q</blockquote>"),
            [0, 0, 0],
        ),
        // Text in a dropped element is nothing to fold under.
        ("<title>t</title><blockquote>q</blockquote>", false, true, "<blockquote>q</blockquote>", [0, 0, 0]),
    ]);
}

#[test]
fn without_fold_takes_the_fold_out_and_nothing_else() {
    let sanitized = sanitize("<p>Thanks!</p><blockquote>quoted</blockquote><p>tail</p>", false, true).html;
    assert_eq!(without_fold(&sanitized), "<p>Thanks!</p><blockquote>quoted</blockquote><p>tail</p>");
    assert_eq!(without_fold("<p>no fold</p>"), "<p>no fold</p>");
    assert_eq!(without_fold(&format!("a{FOLD_OPEN}b")), "ab");
    assert_eq!(without_fold(&format!("a{FOLD_OPEN}<details>b</details>c{FOLD_CLOSE}")), "a<details>b</details>c");
}

// -- as a browser reads a message ----------------------------------------------------------------------------------

#[test]
fn a_slash_closes_nothing_but_a_void_tag_svg_and_math() {
    // HTML ignores the slash on any other element, so what follows is inside it, as the browser shows it. Closing
    // each at once would make `<div/>after` `<div></div>after`, and show the text of `<script/>alert(1)`.
    holds(&[
        ("<br/>x", false, true, "<br/>x", [0, 0, 0]),
        ("<div/>after", false, true, "<div>after", [0, 0, 0]),
        ("<b/>x", false, true, "<b>x", [0, 0, 0]),
        ("<SPAN/>x", false, true, "<span>x", [0, 0, 0]),
        ("<blink/>x", false, true, "x", [0, 0, 0]),
        ("<a href='javascript:alert(1)'/>x", false, true, "<a>x", [0, 1, 0]),
        (
            "<a href='https://example.test/'/>x",
            false,
            true,
            "<a href=\"https://example.test/\" rel=\"noopener noreferrer nofollow\" target=\"_blank\">x",
            [0, 0, 0],
        ),
        // So a script, an iframe, a title or a style that "closes itself" holds the rest of the message.
        ("<script/>alert(1)", false, true, "", [0, 0, 0]),
        ("<SCRIPT/>alert(1)", false, true, "", [0, 0, 0]),
        ("<iframe src='https://e.example.test/' />after", false, true, "", [0, 0, 0]),
        ("<title/>after", false, true, "", [0, 0, 0]),
        ("<style/>p{}", false, true, "", [0, 0, 0]),
        // A browser closes <svg/> and <math/> at once, and inside them any tag written to close itself.
        ("<svg/>after", false, true, "after", [0, 0, 0]),
        ("<math/>after", false, true, "after", [0, 0, 0]),
        ("<svg><svg/>inner</svg>after", false, true, "after", [0, 0, 0]),
        ("<img src='https://e.example.test/a.png' onerror=alert(1) />", false, true, "<img/>", [1, 0, 0]),
    ]);
}

#[test]
fn raw_text_ends_where_a_browser_ends_it() {
    holds(&[
        // A script's text that opens a comment holds a <script>...</script> of its own: the script doesn't end at
        // the first </script>, which would show the x.
        ("<script><!--<script></script>x</script>after", false, true, "after", [0, 0, 0]),
        // Inside <svg> a <style> is SVG's, whose text is markup: </svg> ends it, and what follows is shown. Read as
        // raw text to </style>, all the rest of the message would go with the <svg>.
        ("<svg><style></svg>after</style>more", false, true, "aftermore", [0, 0, 0]),
        // A CDATA section is one only inside <svg> or <math>.
        ("<svg><![CDATA[</svg>]]>after</svg>more", false, true, "more", [0, 0, 0]),
        ("<![CDATA[x]]>y", false, true, "y", [0, 0, 0]),
        // A <noembed>'s and a <noframes>'s text is raw too, and a browser shows none of it.
        ("<noembed><b>x</b></noembed>y", false, true, "y", [0, 0, 0]),
        ("<noframes><b>x</b></noframes>y", false, true, "y", [0, 0, 0]),
        // Scripting is off in the frame, so a <noscript> holds markup.
        ("<noscript></noscript><b>x</b>", false, true, "<b>x</b>", [0, 0, 0]),
    ]);
}

#[test]
fn characters_are_read_as_a_browser_reads_them() {
    holds(&[
        // A NUL in text is dropped; anywhere else it is U+FFFD, so a scheme holding one is none that is kept.
        ("x\u{0}y", false, true, "xy", [0, 0, 0]),
        ("<p title='a\u{0}b'>c</p>", false, true, "<p title=\"a\u{fffd}b\">c</p>", [0, 0, 0]),
        ("<a href='https\u{0}://example.test'>c</a>", false, true, "<a>c</a>", [0, 1, 0]),
        // Line breaks are made one: no \r is kept.
        ("a\r\nb\rc", false, true, "a\nb\nc", [0, 0, 0]),
        ("<p title='a\r\nb'>c</p>", false, true, "<p title=\"a\nb\">c</p>", [0, 0, 0]),
        // A reference to a control character keeps it; one to NUL, a surrogate or past Unicode is U+FFFD.
        ("&#0;&#x80;&#xD800;&#1;&#x110000;", false, true, "\u{fffd}\u{20ac}\u{fffd}\u{1}\u{fffd}", [0, 0, 0]),
        // In an attribute, a named reference with no semicolon before a letter, a digit or = is text.
        (
            "<a href=https://example.test/?a=1&copy=2>x</a>",
            false,
            true,
            "<a href=\"https://example.test/?a=1&amp;copy=2\" rel=\"noopener noreferrer nofollow\" target=\"_blank\">x</a>",
            [0, 0, 0],
        ),
        ("<p title='&amp x &lt'>y</p>", false, true, "<p title=\"&amp; x &lt;\">y</p>", [0, 0, 0]),
        // A byte order mark is text already decoded, like any other character.
        ("\u{feff}hello", false, true, "\u{feff}hello", [0, 0, 0]),
    ]);
}

#[test]
fn an_attribute_named_twice_is_the_first() {
    // The second is never read: it is neither kept nor counted.
    holds(&[
        (
            "<a href='https://example.test/' href='javascript:x'>c</a>",
            false,
            true,
            "<a href=\"https://example.test/\" rel=\"noopener noreferrer nofollow\" target=\"_blank\">c</a>",
            [0, 0, 0],
        ),
        ("<a href='javascript:x' href='https://example.test/'>c</a>", false, true, "<a>c</a>", [0, 1, 0]),
    ]);
}

#[test]
fn a_tag_reads_as_a_browser_reads_it() {
    holds(&[
        ("</p foo>x", false, true, "</p>x", [0, 0, 0]),
        ("<p\tclass=x\nalign=center>y</p>", false, true, "<p align=\"center\">y</p>", [0, 0, 0]),
        ("<p align=center/>y", false, true, "<p align=\"center/\">y", [0, 0, 0]),
        ("<img/src=x>", false, true, "<img/>", [0, 0, 0]),
        (
            "<a/href='https://example.test'>x</a>",
            false,
            true,
            "<a href=\"https://example.test\" rel=\"noopener noreferrer nofollow\" target=\"_blank\">x</a>",
            [0, 0, 0],
        ),
        ("<p =x>y</p>", false, true, "<p>y</p>", [0, 0, 0]),
        ("<div title=a'b>c</div>", false, true, "<div title=\"a&#x27;b\">c</div>", [0, 0, 0]),
        ("</3>y", false, true, "y", [0, 0, 0]),
        ("</>y", false, true, "y", [0, 0, 0]),
    ]);
}

#[test]
fn a_long_message_is_read_whole() {
    let paragraphs = "<p>Line <b>bold</b> &amp; more</p>".repeat(20_000);
    let out = sanitize(&paragraphs, false, true).html;
    assert_eq!(out, "<p>Line <b>bold</b> &amp; more</p>".repeat(20_000));
}

#[test]
fn a_dropped_element_holding_all_it_can_open_answers_each_end_tag_without_reading_it_all() {
    // A body as long as a reader shows (`HTML_CAP`, two million characters), with as much open in a dropped button,
    // form or svg as the sanitizer keeps track of, then end tags to the end: each answered by counts, or by what an
    // end tag of its name was answered last, not by reading all that is open, so the body takes about as long as the
    // same end tags with nothing open. Read all through for each, the first took 18 seconds, dozens of times the plain
    // run's, and the svg four times as long.
    //
    // The two are timed in turn, round by round, and the least of each compared, until it is within three times or
    // three rounds have run. A machine busy with other work (other test binaries, other builds) can give the test's
    // process a tenth of the time that passes, and a burst of it falls on one timing only; the least of each is the
    // time the sanitizer took itself.
    const CAP: usize = 2_000_000;
    let time = |html: &str| {
        let started = std::time::Instant::now();
        let _ = sanitize(html, false, true);
        started.elapsed()
    };
    let bodies = [
        format!("{}<button>{}", "<b>".repeat(300), "<span>".repeat(250)),
        format!("{}<button>{}", "<b>".repeat(300), "<div>".repeat(250)),
        format!("<table><tr><td>{}<form>{}", "<span>".repeat(300), "<i>".repeat(250)),
        format!("<form>{}<svg>", "<div>".repeat(250)),
        format!("<svg>{}", "<g>".repeat(250)),
    ];
    for (body, end) in bodies.iter().zip(["</q>", "</h1>", "</b>", "</ul>", "</q>"]) {
        let html = format!("{body}{}", end.repeat((CAP - body.len()) / end.len()));
        let bare = end.repeat(CAP / end.len());
        let (mut took, mut nothing_open) = (std::time::Duration::MAX, std::time::Duration::MAX);
        for _ in 0..3 {
            took = took.min(time(&html));
            nothing_open = nothing_open.min(time(&bare));
            if took < nothing_open * 3 {
                break;
            }
        }
        assert!(took < nothing_open * 3, "{end}: {took:?} against {nothing_open:?} with nothing open");
    }
}
