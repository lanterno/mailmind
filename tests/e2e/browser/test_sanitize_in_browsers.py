"""The sanitizer against a browser's own parser (#82; test-strategy.md section 6, "The sanitizer removes everything active").
core/crates/mm-content/tests/sanitize.rs and sanitize_mutations.rs read the sanitizer's output with html5ever's
tokenizer, which isn't all of how a browser reads it: mutation XSS lives in the difference (markup a browser's tree
builder moves, closes or reopens, so that what was text or an attribute becomes an element). Here each engine a page
may be read in (Chromium, Firefox and WebKit, which mutate markup each in its own way) reads what the server answers for a
message, as the Python app's tests/security/test_sanitize_in_browsers.py had Chromium and Firefox read the sanitizer's
output: it parses the document a frame loads with its own `DOMParser`, serializes the body it built and
parses that again, as a document and as `innerHTML` does when a page copies markup, and nothing active may be in any of
the trees: nothing off the sanitizer's allowlist (so no script, frame, form, plugin, base, SVG or MathML), no handler,
no URL that runs, and with images blocked, nothing that loads from a server.

The inputs are the Python suite's attacks, its mutation-XSS classics, and the 4,000 it drew from a fixed seed out of
the pieces those are made of, drawn here as it drew them, so a failure is the same on every run and prints its input.
Each input is a message of its own, since what one leaves open (a comment, a `<plaintext>`) would swallow the next: all
are delivered, one sync stores them, and the server sanitizes each as its frame's document is asked for, with images
blocked and with them loaded. Then the sanitizer is taken away (the protocol's `unsanitized on`) and the engine reads the
same messages again, and finds what acts: or reading nothing in them sanitized would say nothing. The fixed point (the
output is its own sanitizing) and a longer seeded run are sanitize_mutations.rs's.

Each test that reads runs once in each engine (`every_engine`, tests/e2e/browser/conftest.py). The rest of
tests/e2e/browser is Chromium's, which `just setup` installs; an engine that isn't installed is skipped, saying how to
install it, and `just test-engines` installs Firefox and WebKit and runs this file in all three.
"""
import base64
import random
from urllib.parse import urlencode

import pytest

from fixtures import world as w
import stored

pytestmark = pytest.mark.browser

# mm-content, sanitize/html.rs: ALLOWED, the tags the sanitizer writes, and the <style> its `Writer::style_sheet`
# writes a sanitized sheet in.
ALLOWED = sorted({
    "p", "br", "hr", "div", "span", "a", "b", "i", "u", "s", "strike", "em", "strong", "small", "sub", "sup", "mark",
    "abbr", "cite", "q", "blockquote", "pre", "code", "kbd", "samp", "var", "ul", "ol", "li", "dl", "dt", "dd",
    "table", "thead", "tbody", "tfoot", "tr", "td", "th", "caption", "colgroup", "col", "h1", "h2", "h3", "h4", "h5",
    "h6", "img", "figure", "figcaption", "center", "font", "address", "article", "section", "header", "footer",
    "main", "nav", "aside", "wbr", "time", "details", "summary",
    "style",
})

# tests/security/test_sanitize.py's attacks, a representative of each class a red team tried.
ATTACKS = [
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
]

# test_sanitize_in_browsers.py's mutations: what a browser's tree builder makes an element of.
MUTATIONS = [
    "<svg><style><img src=x onerror=alert(1)></style></svg>",
    "<math><mtext><table><mglyph><style><img src=x onerror=alert(1)>",
    "<math><mi><table><mi><svg><style><img src=x onerror=alert(1)>",
    '<noscript><p title="</noscript><img src=x onerror=alert(1)>">',
    "<form><math><mtext></form><form><mglyph><style></math><img src onerror=alert(1)>",
    '<svg></p><style><a id="</style><img src=1 onerror=alert(1)>">',
    "<!--><img src=x onerror=alert(1)>-->",
    "<![CDATA[><img src=x onerror=alert(1)>]]>",
    "<xmp><img src=x onerror=alert(1)></xmp>",
    "<textarea><img src=x onerror=alert(1)></textarea>",
    "<template><img src=x onerror=alert(1)></template>",
    "<plaintext><img src=x onerror=alert(1)>",
    "<select><style></select><img src=x onerror=alert(1)>",
    '<a href="  javascript:alert(1)">a</a>',
    '<a href="jav&#x09;ascript:alert(1)">a</a>',
    '<a href="&#x6A;&#x61;vascript:alert(1)">a</a>',
    '<a href="javascript&colon;alert(1)">a</a>',
    '<img srcset="x.png 1x, javascript:alert(1) 2x">',
    '<object data="javascript:alert(1)"></object>',
    '<embed src="javascript:alert(1)">',
    "<isindex action=javascript:alert(1) type=image>",
    "<details open ontoggle=alert(1)>",
    "<video><source onerror=alert(1)></video>",
    "<body onload=alert(1)>",
    "<html onmouseover=alert(1)>",
    '<iframe srcdoc="<script>alert(1)</script>"></iframe>',
    "<svg><foreignObject><img src=x onerror=alert(1)></foreignObject></svg>",
    '<math><annotation-xml encoding="text/html"><img src=x onerror=alert(1)></annotation-xml></math>',
    "<img src=https://tracker.example.test/p.gif>",
    "<p style=\"background:url('https://tracker.example.test/p.gif')\">t</p>",
    "<table background=https://tracker.example.test/p.gif><tr><td>t</td></tr></table>",
]

# The attacks that are none as the engines read them, so they find nothing acting in them with the sanitizer gone either: a
# link to another host, which a link may be; a cell's background where no table is, which it drops with the cell; CSS
# in an attribute that holds none; and two whose handler stays inside a quoted value unless what writes it breaks the
# quotes.
INERT = {
    "<a href='//evil/track'>c</a>",
    "<td background='http://evil/o.gif'>x</td>",
    "<font color='expression(alert(1))'>x</font>",
    "<div title='\"></div><img src=x onerror=alert(1)>'>hi</div>",
    "<a href='http://ok' title='x\" onmouseover=\"alert(1)'>y</a>",
}

# What the attacks are made of, as test_sanitize_in_browsers.py listed it.
PIECES = [
    "<svg>", "</svg>", "<math>", "</math>", "<mtext>", "<mglyph>", "<mi>", "<style>", "</style>", "<table>", "</table>",
    "<select>", "</select>", "<noscript>", "</noscript>", "<template>", "</template>", "<form>", "</form>", '<p title="',
    '">', "<!--", "-->", "<![CDATA[", "]]>", "<img src=x onerror=alert(1)>", "<a href=javascript:alert(1)>a</a>", "</p>",
    "<xmp>", "</xmp>", "<textarea>", "</textarea>", "<foreignObject>", "<desc>", '<annotation-xml encoding="text/html">',
    "<div>", "</div>", "<b>", "text", "&lt;img src=x onerror=alert(1)&gt;", "\x00", "<iframe>", "<script>",
    "</script>", "<a href='https://example.test/'>link</a>", "<img src=https://tracker.example.test/p.gif>", "<br/>",
    "<option>", "<frameset>", "<object>", "<base href=//evil.example.test/>", "<p style='color:red'>", "<td>",
]

# The Python run: 4,000 inputs of one to seven pieces, from its seed. A message each, and three documents of each (images
# blocked and loaded, and one with the sanitizer gone), are about a minute's work for the server and an engine, so none
# is left out; they go in PARTS tests, for the suite's processes to share.
DRAWN, SEED, PARTS = 4000, 37, 4


def drawn():
    draw = random.Random(SEED)
    return ["".join(draw.choice(PIECES) for _ in range(draw.randint(1, 7))) for _ in range(DRAWN)]


def message(n, html):
    """A message whose HTML is `html` byte for byte: in base64, so no line ending or NUL of it is the transport's to change."""
    body = base64.encodebytes(html.encode()).decode()
    return (f"From: Mallory <mallory@example.test>\r\nTo: Ada Park <{w.ADA}>\r\nSubject: Input {n}\r\n"
            f"Message-ID: <sanitize-{n}@example.test>\r\nDate: Mon, 02 Nov 2026 11:00:00 +0000\r\nMIME-Version: 1.0\r\n"
            f"Content-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{body}").encode()


def arrived(world, inputs):
    """Each input as a message in Ada's Inbox, all stored by one sync: the copy of each, as a request names one."""
    uids = [world.server.deliver(w.ADA, "INBOX", message(n, html)) for n, html in enumerate(inputs)]
    world.sync(w.ADA, "INBOX")
    with stored.read() as c:
        keys = {r["uid"]: r["message_key"] for r in c.execute(
            "SELECT uid, message_key FROM messages WHERE account=? AND folder='INBOX'", (w.ADA,))}
    return [{"key": keys[uid], "folder": "INBOX", "uid": uid} for uid in uids]


def document(app, copy, images):
    """The document the copy's frame loads, sanitized by the server, with images blocked or loaded."""
    r = app.get("/api/message/body.html?" + urlencode({**copy, "images": int(images)}))
    assert r.status == 200
    return r.body.decode()


# A browser's reading of one document: what in the trees it builds would act. `acting` is the Python test's reading of
# a tree, which named the elements that act; this holds every element to the allowlist instead, which has none of
# them.
READ = r"""
([cases, allowed]) => {
  const ALLOWED = new Set(allowed);
  const URLS = ["href", "src", "srcset", "action", "formaction", "xlink:href", "poster", "background", "data", "cite",
    "longdesc", "ping", "manifest", "codebase", "lowsrc", "dynsrc", "srcdoc"];
  const XHTML = "http://www.w3.org/1999/xhtml";
  // As a browser reads a URL's scheme: control characters and spaces anywhere in it don't count.
  const plain = (v) => v.replace(/[\u0000- \u007f-\u009f]/g, "").toLowerCase();
  // mm-content, sanitize/css.rs: DATA_IMAGE, the raster images a data: URL may be.
  const runs = (v) => /^(javascript|vbscript|livescript|mocha):/.test(v) || /^data:(?!image\/(png|jpe?g|gif|webp|bmp);)/.test(v);
  const remote = (v) => /^(https?:)?\/\//.test(v);
  const css = (v, blocked, where, found) => {
    if (/expression\(|javascript:|vbscript:|-moz-binding|behavior:|@import/.test(v)) found.push(`style that runs ${where}`);
    if (blocked && /url\((['"]?)(https?:)?\/\//.test(v)) found.push(`style that loads ${where}`);
  };
  const acting = (elements, blocked) => {
    const found = [];
    for (const el of elements) {
      const name = el.localName.toLowerCase();
      if (el.namespaceURI !== XHTML) found.push(`${name} in ${el.namespaceURI}`);
      if (!ALLOWED.has(name)) found.push(`a ${name}`);
      if (name === "style") css(plain(el.textContent), blocked, "in a sheet", found);
      for (const a of el.attributes) {
        const n = a.name.toLowerCase();
        if (n.startsWith("on")) found.push(`${n} on ${name}`);
        if (URLS.includes(n)) {
          const parts = n === "srcset" ? a.value.split(",").map((p) => plain(p.trim().split(/\s+/)[0] || "")) : [plain(a.value)];
          for (const v of parts) {
            if (runs(v)) found.push(`${n}=${v.slice(0, 20)} on ${name}`);
            if (blocked && n !== "href" && n !== "cite" && remote(v)) found.push(`${n} loads ${v.slice(0, 30)} on ${name}`);
          }
        }
        if (n === "style") css(plain(a.value), blocked, `on ${name}`, found);
      }
    }
    return found;
  };
  const parsed = (html) => new DOMParser().parseFromString(html, "text/html");
  // The frame's document: its head is the frame's own (mm-content, frame.rs: document()), and all of the message is
  // in its body.
  const framed = (html, blocked) => {
    const doc = parsed(html);
    const head = [...doc.head.children].map((el) => el.outerHTML).join("");
    const found = head === '<meta charset="utf-8"><base target="_blank">' ? [] : [`a head of ${head.slice(0, 80)}`];
    for (const a of [...doc.documentElement.attributes, ...doc.body.attributes]) {
      if (a.name !== "lang") found.push(`${a.name} on the document`);
    }
    return { found: [...found, ...acting(doc.body.querySelectorAll("*"), blocked)], again: doc.body.innerHTML };
  };
  // The body a browser built, serialized and read again as a document of its own: a sheet that leads it is in its head.
  const reread = (html, blocked) => {
    const doc = parsed(html);
    const found = [];
    for (const a of [...doc.documentElement.attributes, ...doc.body.attributes]) found.push(`${a.name} on the document`);
    return [...found, ...acting(doc.querySelectorAll("head *, body *"), blocked)];
  };
  // And as a page that copies it reads it: into an element of a document with no window, so nothing in it loads or runs.
  const copied = (html, blocked) => {
    const into = document.implementation.createHTMLDocument("").createElement("div");
    into.innerHTML = html;
    return acting(into.querySelectorAll("*"), blocked);
  };
  return cases.map(([html, blocked]) => {
    const first = framed(html, blocked);
    return [...first.found,
            ...reread(first.again, blocked).map((f) => `after a round: ${f}`),
            ...copied(first.again, blocked).map((f) => `copied into a page: ${f}`)];
  });
}
"""


def read_by(page, cases):
    """What the engine finds acting in each [document, images blocked], on a page that holds nothing: it asked for nothing
    as it read them, and said nothing."""
    found = page.pw.evaluate(READ, [cases, ALLOWED])
    assert len(found) == len(cases)
    assert page.problems == [], page.problems
    assert page.blocked == [], page.blocked
    return found


def acting(page, app, inputs, copies, ways=(True, False)):
    """(input, document, what acts in it) wherever the engine found something acting in the document the server answers for
    an input's copy, with images blocked and with them loaded."""
    cases = [(html, document(app, copy, images=not blocked), blocked)
             for html, copy in zip(inputs, copies) for blocked in ways]
    found = read_by(page, [[doc, blocked] for _, doc, blocked in cases])
    return [(given, doc, said) for (given, doc, _), said in zip(cases, found) if said]


def told(acting):
    return "\n".join(f"{given!r}\n  -> {doc!r}\n  {said}" for given, doc, said in acting[:5])


def test_the_reading_finds_what_acts(every_engine):
    """Or the tests below say nothing: each thing they hold absent is found where it is."""
    page = every_engine
    frame = '<!doctype html><html lang="en"><head><meta charset="utf-8"><base target="_blank"></head><body>{}</body></html>'
    cases = {
        "<script>alert(1)</script>": ["a script"],
        "<img src=x onerror=alert(1)>": ["onerror on img"],
        "<a href='java\tscript:alert(1)'>x</a>": ["href=javascript:alert(1) on a"],
        "<svg><style><img src=x onerror=alert(1)></style></svg>": ["a svg"],
        "<img src=https://tracker.example.test/p.gif>": ["src loads https://tracker.example.test/p on img"],
        "<p style='background:url(https://tracker.example.test/p.gif)'>x</p>": ["style that loads on p"],
        "<form><input></form>": ["a form", "a input"],
        "</head><base href=//evil.example.test/>": ["a base"],
        "<p>x</p>": [],
    }
    found = read_by(page, [[frame.format(html), True] for html in cases])
    for (html, expected), said in zip(cases.items(), found):
        for each in expected:
            assert each in said, (html, said)
        assert bool(said) == bool(expected), (html, said)
    # What a tree builder moves is found only after the round. Each engine moves the <mglyph> out of the table as HTML's,
    # whose <style> holds the <img> as text; read back, the <mglyph> is the math's, and the <img> in its <style> an element.
    mutation = read_by(page, [[frame.format("<math><mtext><table><mglyph><style><img src=x onerror=alert(1)>"), True]])[0]
    assert "onerror on img" not in mutation and "after a round: onerror on img" in mutation, mutation
    assert "copied into a page: onerror on img" in mutation, mutation
    # A message that reaches into the frame's head is found there.
    assert read_by(page, [[frame.format("").replace("</head>", "<script></script></head>"), True]])[0] != []


def test_a_message_reaches_the_sanitizer_as_it_was_written(app, world):
    """Base64 carries every input whole, so what the server sanitizes is the input and not what a transport made of it."""
    inputs = ATTACKS + MUTATIONS + ["\x00", "a\r\nb\rc\n", "<p title=\"\x00\">"]
    copies = arrived(world, inputs)
    app.unsanitized()
    for html, copy in zip(inputs, copies):
        r = app.get("/api/message/body?" + urlencode(copy))
        assert r.status == 200 and r.json["html"] == html, (html, r.json["html"])


def test_nothing_of_an_attack_acts_once_a_browser_has_read_what_the_server_sanitized(every_engine, app, world):
    page = every_engine
    inputs = ATTACKS + MUTATIONS
    copies = arrived(world, inputs)
    found = acting(page, app, inputs, copies)
    assert found == [], told(found)
    # Or that says nothing: with the sanitizer gone, the engine finds every one of them acting in the same documents.
    app.unsanitized()
    unsanitized = {given for given, _, _ in acting(page, app, inputs, copies, ways=(True,))}
    assert set(inputs) - unsanitized == INERT


@pytest.mark.parametrize("part", range(PARTS))
def test_nothing_of_a_drawn_input_acts_once_a_browser_has_read_what_the_server_sanitized(every_engine, app, world, part):
    page = every_engine
    inputs = drawn()[part::PARTS]
    copies = arrived(world, inputs)
    found = acting(page, app, inputs, copies)
    assert found == [], told(found)
    # With the sanitizer gone most of them act: the rest are pieces that do nothing (text, a <div>, a link).
    app.unsanitized()
    unsanitized = {given for given, _, _ in acting(page, app, inputs, copies, ways=(True,))}
    assert len(unsanitized) > len(set(inputs)) // 2
