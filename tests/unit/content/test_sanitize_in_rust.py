"""The HTML sanitizer, now the Rust core's, writes what the Python app's sanitizer wrote before it wherever the two read
a message alike, and wherever they don't, writes nothing a browser would run or fetch unasked.

The Python sanitizer is kept below as the oracle: as it was, but for what the core has changed since, each change marked
`the core now`. Python's CSS sanitizer wrote values, selectors and conditions a browser could read otherwise than it
checked them, so now nothing written marks a comment, breaks a line or leaves a bracket open. It reads text alone, so
the core's answers as it does for any text at all: the tests generate it, take each cap to its edge, and go through every character there
is where Python's `str` and `re` read characters their own way (spaces, word characters, lower-casing, ignored case).
Its HTML went through Python's html.parser, which reads some broken markup otherwise than a browser does. The core reads
it with html5ever's tokenizer, the one browsers' parsing follows, and its readings win: where the two parsers agree the
answers are equal, and on any markup at all, what the core writes is safe when read back, and reads back to itself.
core/crates/mm-content/tests/ pins answers on the Rust side, the places the readings differ among them.
"""
import functools
import itertools
import re
import string
from collections.abc import Iterator
from html import escape
from html.parser import HTMLParser
from types import SimpleNamespace
from typing import Literal, Protocol

import mailmind_leaves
import pytest
from hypothesis import HealthCheck, given, settings
from hypothesis import strategies as st

from mailmind.content.sanitize import html as sanitizer

# ── the oracle: mailmind/content/sanitize/html.py as it was, and what the core changed since ──────────────────────────

# Tags whose CONTENT is also dropped (containers — wait for the close tag).
DROP_WITH_CONTENT = {
    "script", "head", "title", "iframe", "object", "applet",   # "style" captured + sanitized
    "form", "button", "select", "textarea", "noscript", "template",
    "svg", "math", "frameset", "xml",
}
# Dangerous VOID/empty tags — drop the tag itself but NEVER enter skip mode
# (they have no end tag; skipping-until-close would swallow the whole document).
DROP_VOID = {"meta", "link", "base", "input", "frame", "source", "param", "keygen",
             "embed"}   # the core now: <embed> is void, so it swallowed the rest of the message
# the core now: a dropped <head> ends where a browser ends it, at any tag but these, at text that isn't space, and at
# </body>, </html> and </br>, since a message may leave its </head> out; nothing in a <template> ends it.
HEAD_HOLDS = {"base", "basefont", "bgsound", "link", "meta", "title", "noscript", "noframes", "style", "script",
              "template", "head", "html"}
# Allowed tags (everything else is unwrapped: tag dropped, text kept).
ALLOWED = {
    "p", "br", "hr", "div", "span", "a", "b", "i", "u", "s", "strike", "em",
    "strong", "small", "sub", "sup", "mark", "abbr", "cite", "q", "blockquote",
    "pre", "code", "kbd", "samp", "var", "ul", "ol", "li", "dl", "dt", "dd",
    "table", "thead", "tbody", "tfoot", "tr", "td", "th", "caption", "colgroup",
    "col", "h1", "h2", "h3", "h4", "h5", "h6", "img", "figure", "figcaption",
    "center", "font", "address", "article", "section", "header", "footer", "main",
    "nav", "aside", "wbr", "time", "details", "summary",
}
VOID = {"br", "hr", "img", "col", "wbr"}
# Per-tag allowed attributes. '*' applies to every allowed tag.
ATTRS = {
    "*": {"dir", "title", "lang", "align", "colspan", "rowspan", "width", "height",
          "valign", "span", "start", "datetime"},
    "a": {"href"},
    # the core now: a table-built mail's own colours, spacing and type, each a plain value that names nothing to load
    "img": {"src", "alt", "border"},
    "table": {"bgcolor", "border", "cellpadding", "cellspacing"},
    "thead": {"bgcolor"}, "tbody": {"bgcolor"}, "tfoot": {"bgcolor"}, "tr": {"bgcolor"},
    "td": {"colspan", "rowspan", "bgcolor"}, "th": {"colspan", "rowspan", "bgcolor"},
    "font": {"color", "face", "size"},
}
URL_ATTR = {"a": "href", "img": "src"}
SAFE_URL = re.compile(r"^\s*(https?:|mailto:|cid:)", re.I)
# strip whitespace/control chars an attacker uses to hide the scheme (e.g. "java\tscript:")
_CTRL = re.compile(r"[\x00-\x20   ]")
_DATA_IMG = re.compile(r"^\s*data:image/(png|jpe?g|gif|webp|bmp);", re.I)  # raster only, no svg+xml (active content)
_BAD_VAL = re.compile(r"(expression\s*\(|javascript\s*:|vbscript\s*:|behaviou?r\s*:|-moz-binding|@import|&\s*\{|/\*)", re.I)


# ─────────────────────────────────────────────────────────────────────────────
# CSS SANITIZER (stdlib only). Two public entries share one declaration core.
# Never raises; fails closed by dropping the offending declaration/rule.
#
# Security invariant (defeats decode-desync): every value is reduced ONCE to a
# single canonical decoded string. Matching, url()-scanning, AND emission all
# derive from THAT string (matching only additionally lowercases). Nothing reaches
# output that the gate did not see post-decode. A residual backslash / control char
# / stray `url(` / `var(` after canonicalization => drop the declaration.
# Designed + adversarially red-teamed (4 attack classes; all hardenings applied).
# ─────────────────────────────────────────────────────────────────────────────

# Hard caps (DoS): bound work BEFORE any O(n) normalization runs.
_CSS_INLINE_MAX      = 4096      # raw style="..." value cap (pre-normalize). Over => "".
_CSS_DECL_VAL_MAX    = 1024      # per-declaration value cap (post-normalize). Over => drop decl.
_CSS_PROP_MAX        = 64        # property-name cap. Over => drop decl.
_CSS_INLINE_DECLS    = 64        # max declarations per inline style. Over => stop.
_CSS_SHEET_MAX       = 50_000    # <style> input cap. Truncated beyond.
_CSS_SHEET_RULES     = 1000      # max rules processed in a stylesheet.
_CSS_SHEET_DECLS     = 256       # max declarations per rule block.
_CSS_NEST_MAX        = 3         # max @media/@supports/@layer recursion depth.
_CSS_SELECTOR_MAX    = 512       # selector text cap. Over => drop rule.
_CSS_URL_ARG_MAX     = 4096      # url() argument cap. Over => drop decl.

# Allowed properties (matched on normalized name). Anything else dropped silently.
CSS_ALLOWED_PROPS = {
    # color / text
    "color", "background-color", "opacity",
    "font", "font-family", "font-size", "font-style", "font-weight",
    "font-variant", "font-stretch", "line-height", "letter-spacing",
    "word-spacing", "text-align", "text-decoration", "text-decoration-line",
    "text-decoration-color", "text-decoration-style", "text-transform",
    "text-indent", "text-overflow", "text-shadow", "white-space",
    "word-break", "word-wrap", "overflow-wrap", "direction", "unicode-bidi",
    "vertical-align", "list-style-type", "list-style-position",
    # box model
    "margin", "margin-top", "margin-right", "margin-bottom", "margin-left",
    "padding", "padding-top", "padding-right", "padding-bottom", "padding-left",
    "border", "border-width", "border-style", "border-color",
    "border-top", "border-right", "border-bottom", "border-left",
    "border-top-width", "border-top-style", "border-top-color",
    "border-right-width", "border-right-style", "border-right-color",
    "border-bottom-width", "border-bottom-style", "border-bottom-color",
    "border-left-width", "border-left-style", "border-left-color",
    "border-radius", "border-top-left-radius", "border-top-right-radius",
    "border-bottom-left-radius", "border-bottom-right-radius",
    "border-collapse", "border-spacing", "box-shadow", "box-sizing", "outline",
    # sizing
    "width", "height", "min-width", "min-height", "max-width", "max-height",
    # layout (presentational, no overlay risk)
    "display", "float", "clear", "overflow", "overflow-x", "overflow-y",
    "visibility", "table-layout", "caption-side", "empty-cells",
    # url-bearing (gated, see _css_gate_urls)
    "background", "background-image", "background-repeat", "background-position",
    "background-size", "background-clip", "background-origin", "background-attachment",
    "list-style", "list-style-image",
    # value-restricted specials
    "position",
}

# Properties that may legitimately carry a url() token. ALL others reject any url().
CSS_URL_PROPS = {
    "background", "background-image", "list-style", "list-style-image",
}

# Value-restricted properties: every space-token must be in the allow-set (per-token).
CSS_PROP_VALUE_ALLOW = {
    "position": {"static", "relative", "inherit", "initial", "unset", "revert"},
}

# Keyword-only properties: reject if normalized value contains a function/url/scheme.
CSS_KEYWORD_ONLY = {
    "display", "float", "clear", "overflow", "overflow-x", "overflow-y",
    "visibility", "position", "table-layout", "border-collapse",
    "caption-side", "empty-cells", "white-space", "text-transform",
    "text-align", "font-style", "font-weight", "list-style-type",
    "list-style-position", "vertical-align", "box-sizing", "direction",
    "unicode-bidi", "word-break",
}

# Sizing props where a viewport/percentage curtain enables full-pane spoofing.
CSS_SIZING_PROPS = {
    "width", "height", "min-width", "min-height", "max-width", "max-height",
}
# Viewport units (and % heights) that let an email paint a full-pane fake panel.
_CSS_VIEWPORT_UNIT = re.compile(r"(?<![a-z])(vh|vw|vmin|vmax|dvh|svh|lvh|dvw|svw|lvw)(?![a-z])", re.I)

# Value denylist, matched on the DECODED + lowercased value. Each arm is a flat
# alternation (no nested quantifiers) => linear time, no catastrophic backtracking.
_CSS_BAD_VAL = re.compile(
    r"(expression\s*\("
    r"|javascript\s*:"
    r"|vbscript\s*:"
    r"|behaviou?r\s*:?"
    r"|-moz-binding"
    r"|binding\s*:"
    r"|@import"
    r"|@charset"
    r"|@namespace"
    r"|image-set\s*\("       # image-set() can carry remote url()s; not needed
    r"|<\s*/?\s*style"
    r"|[<>]"                 # any raw angle bracket => drop (protects <style> emit path)
    r"|&\s*\{"               # HTC / XBL
    r"|\\"                   # any residual backslash AFTER decode => malformed/recursive => drop
    r")", re.I)

# Functional notations that re-introduce indirection / re-expansion risk.
_CSS_BAD_FUNC = re.compile(r"(var|env|attr|image-set|cross-fade|element|paint)\s*\(", re.I)

# CSS hex-escape: \ + 1..6 hex + optional single trailing whitespace.
_CSS_HEX_ESC = re.compile(r"\\([0-9a-fA-F]{1,6})[ \t\r\n\f]?")
# CSS escape of a literal (non-hex) char: \X  (X is a single non-hex, non-newline char).
_CSS_CHAR_ESC = re.compile(r"\\([^0-9a-fA-F\r\n\f])")
# url(...) token, honoring optional single/double quotes. Scanned on the DECODED string.
_CSS_URL_TOKEN = re.compile(r"url\(\s*(\"[^\"]*\"|'[^']*'|[^)]*)\s*\)", re.I)
# canonical, already-safe url("...") form we re-emit (used by the belt-and-suspenders check)
_CSS_CANON_URL = re.compile(r"url\(\"(?:[^\"\\]|\\.)*\"\)")


class CssContext(Protocol):
    """What the CSS sanitizer reads of its caller and tells it: _San is the one that renders."""
    load_images: bool
    blocked_css_urls: int


# One top-level unit of a stylesheet: ('rule', selector, block), or ('at', at_keyword, prelude, block).
type _CssUnit = tuple[Literal["rule"], str, str] | tuple[Literal["at"], str, str, str | None]


def _css_decode_escapes(s: str) -> str:
    """SINGLE explicit pass decoding CSS \\hex and \\char escapes. Output is capped to
    the input length (escapes only shrink), so this cannot expand. Non-recursive: a
    backslash that the decode leaves behind (recursive/malformed escape) is caught by
    the `\\` arm of _CSS_BAD_VAL => fail closed."""
    if "\\" not in s:
        return s
    def _hex(m: re.Match[str]) -> str:
        try:
            cp = int(m.group(1), 16)
            if cp == 0 or cp > 0x10FFFF:
                return "�"
            return chr(cp)
        except Exception:
            return ""
    s = _CSS_HEX_ESC.sub(_hex, s)
    s = _CSS_CHAR_ESC.sub(lambda m: m.group(1), s)
    return s[:_CSS_DECL_VAL_MAX * 2]


def _css_breaks_out(value: str) -> bool:
    """Whether a decoded value, written out as it reads, would end its declaration or its rule early: a `;` outside any
    string or parentheses, a brace outside a string, or a string or parenthesis left open. An escaped quote decodes to a
    bare one, so `"a\\";position:fixed` would read as a string, then a declaration of its own. Fail closed."""
    # the core now: a square bracket is held as a parenthesis is, each closed by its own match, and a line break in a
    # string breaks out, as a browser ends the string there. Selectors and conditions are held to it too.
    quote, opened = "", []
    for ch in value:
        if quote:
            if ch == quote:
                quote = ""
            elif ch in "\n\r\f":
                return True
        elif ch in "\"'":
            quote = ch
        elif ch in "([":
            opened.append(ch)
        elif ch in ")]":
            if not opened or opened.pop() != "(["[")]".index(ch)]:
                return True
        elif ch in "{}" or (ch == ";" and not opened):
            return True
    return bool(quote) or bool(opened)


def _css_written(css: str) -> str:
    """the core now: what a style attribute or a sheet is about to be is written only if a browser reads it as written:
    no comment mark, line break or backslash, and every string, brace, parenthesis and square bracket closed by its own
    match."""
    if "/*" in css or "*/" in css or any(ch in css for ch in "\n\r\f\\"):
        return ""
    quote, opened = "", []
    for ch in css:
        if quote:
            if ch == quote:
                quote = ""
        elif ch in "\"'":
            quote = ch
        elif ch in "{([":
            opened.append(ch)
        elif ch in "})]":
            if not opened or opened.pop() != "{(["["})]".index(ch)]:
                return ""
    return "" if quote or opened else css


def _css_strip_comments(s: str) -> str:
    """Remove /* ... */ including an unterminated /* to EOF. Only removes => no growth."""
    out: list[str] = []
    i, n = 0, len(s)
    while i < n:
        j = s.find("/*", i)
        if j < 0:
            out.append(s[i:])
            break
        out.append(s[i:j])
        k = s.find("*/", j + 2)
        if k < 0:
            break               # unterminated comment: drop to EOF
        i = k + 2
    return "".join(out)


def _css_canonical(raw: str) -> tuple[str, str]:
    """Reduce a raw value to the ONE canonical string used for BOTH matching and
    emission. Order: strip-comments -> decode-escapes -> control-strip -> ws-collapse.
    Returns (canon, lowered): emission uses `canon`; decisions use `lowered`
    (== canon.lower()). They are byte-identical except for case."""
    s = _css_strip_comments(raw)
    s = _css_decode_escapes(s)
    s = _CTRL.sub(" ", s)                 # NBSP/tab/control -> space (defeats java\xa0script)
    s = re.sub(r"\s+", " ", s).strip()
    return s, s.lower()


def _css_serialize_url(url: str) -> str:
    """Wrap a vetted URL in canonical url("...") with " and \\ escaped, so it can't
    terminate the url(), the declaration, or inject ;}<."""
    esc = url.replace("\\", "\\\\").replace('"', '\\"')
    return 'url("%s")' % esc


def _css_gate_urls(canon: str, lowered: str, prop_is_url: bool, ctx: CssContext) -> str | None:
    """Rewrite/gate EVERY url() token in `canon`. Returns the emitted value (canonical)
    or None to DROP THE ENTIRE DECLARATION. Single rule: ANY disallowed url() token =>
    drop the whole declaration, never a partial value."""
    if "url(" not in lowered:
        return canon                      # nothing to gate
    if not prop_is_url:
        return None                       # url() on a non-url property => drop decl

    drop = [False]
    blocked_remote = [False]

    def _repl(m: re.Match[str]) -> str:
        arg = m.group(1).strip()
        if len(arg) >= 2 and arg[0] in "\"'" and arg[-1] == arg[0]:
            arg = arg[1:-1]
        arg = arg.strip()
        # control-strip BEFORE scheme checks (defeats url(java\tscript:...))
        arg_clean = _CTRL.sub("", arg)
        # Post-decode, a url() arg must be clean: no backslash, no control, no whitespace,
        # no nested url/quote. Anything left => the browser could re-expand => drop.
        if (not arg_clean or len(arg_clean) > _CSS_URL_ARG_MAX
                or "\\" in arg or arg_clean != arg
                or re.search(r"\s", arg) or '"' in arg or "'" in arg
                or "url(" in arg.lower() or "(" in arg or ")" in arg):
            drop[0] = True
            return ""
        low = arg_clean.lower()
        # data:image raster (NOT svg+xml): inline, no network -> keep regardless of consent.
        if _DATA_IMG.match(arg_clean):
            return _css_serialize_url(arg_clean)
        # remote http(s): tracker/beacon vector. Gate on consent, count in a DISTINCT counter.
        if low.startswith(("http:", "https:")) and SAFE_URL.match(arg_clean):
            if not ctx.load_images:
                blocked_remote[0] = True
                drop[0] = True
                return ""
            return _css_serialize_url(arg_clean)
        # everything else (svg, cid:, data:non-image, relative, javascript:, empty) => drop
        drop[0] = True
        return ""

    out = _CSS_URL_TOKEN.sub(_repl, canon)
    if blocked_remote[0]:
        ctx.blocked_css_urls = getattr(ctx, "blocked_css_urls", 0) + 1
    if drop[0]:
        return None
    return out


def _css_sanitize_one(prop: str, raw_val: str, ctx: CssContext) -> str | None:
    """One declaration -> 'prop:val' (canonical) or None. Never raises to caller."""
    prop = prop.strip().lower()
    prop = _css_decode_escapes(prop).strip().lower()
    if not prop or len(prop) > _CSS_PROP_MAX or prop not in CSS_ALLOWED_PROPS:
        return None

    canon, lowered = _css_canonical(raw_val)
    if not canon or len(canon) > _CSS_DECL_VAL_MAX:
        return None

    # 1) global value denylist (runs on decoded+lowercased copy)
    if _CSS_BAD_VAL.search(lowered):
        return None
    if _css_breaks_out(canon):
        return None
    # 2) functional-indirection denylist (var/env/attr/image-set/...). url( handled below.
    if _CSS_BAD_FUNC.search(lowered):
        return None
    # 3) sizing curtain guard: reject viewport units and % heights on sizing props
    if prop in CSS_SIZING_PROPS:
        if _CSS_VIEWPORT_UNIT.search(lowered):
            return None
        if "%" in lowered and prop in ("height", "min-height", "max-height"):
            return None
    # 4) per-property value allow-set (every token must match)
    allow = CSS_PROP_VALUE_ALLOW.get(prop)
    if allow is not None:
        toks = [t for t in lowered.replace(",", " ").split(" ") if t]
        if not toks or any(t not in allow for t in toks):
            return None
    # 5) keyword-only props: no function, no url, no scheme, no nested decl
    if prop in CSS_KEYWORD_ONLY:
        if "(" in lowered or "url" in lowered or ":" in lowered or ";" in lowered:
            return None
    # 6) url() gate (single string, decoded) — drops decl on any bad token
    emitted = _css_gate_urls(canon, lowered, prop in CSS_URL_PROPS, ctx)
    if emitted is None:
        return None

    # 7) belt-and-suspenders: nothing reaches output the gate didn't canonicalize.
    if "url(" in emitted.lower():
        residue = _CSS_CANON_URL.sub("", emitted)
        if "url(" in residue.lower():
            return None
    if "\\" in emitted or "<" in emitted or ">" in emitted or "/*" in emitted or "*/" in emitted:   # the core now: /* */
        return None
    emitted = emitted.strip().rstrip(";").strip()
    if not emitted:
        return None
    return "%s:%s" % (prop, emitted)


def _css_split_decls(block: str) -> list[str]:
    """Split a declaration block on top-level ';', respecting url() and strings so a ';'
    inside url("a;b") or a quoted value doesn't desync. Bounded single pass."""
    decls: list[str] = []
    buf: list[str] = []
    i, n = 0, len(block)
    depth = 0
    quote: str | None = None
    while i < n:
        ch = block[i]
        if quote:
            buf.append(ch)
            if ch == "\\" and i + 1 < n:
                buf.append(block[i + 1]); i += 2; continue
            if ch == quote:
                quote = None
            i += 1; continue
        if ch in "\"'":
            quote = ch; buf.append(ch); i += 1; continue
        if ch == "(":
            depth += 1; buf.append(ch); i += 1; continue
        if ch == ")":
            if depth > 0: depth -= 1
            buf.append(ch); i += 1; continue
        if ch == ";" and depth == 0:
            decls.append("".join(buf)); buf = []; i += 1; continue
        buf.append(ch); i += 1
    if buf:
        decls.append("".join(buf))
    return decls


def _css_sanitize_declarations(block: str, ctx: CssContext, max_decls: int) -> str:
    """Shared core: 'p:v;p:v' -> sanitized 'p:v;p:v' (possibly ''). Per-decl fail-closed."""
    out: list[str] = []
    for idx, decl in enumerate(_css_split_decls(block)):
        if idx >= max_decls:
            break
        try:
            if ":" not in decl:
                continue
            prop, _, val = decl.partition(":")
            r = _css_sanitize_one(prop, val, ctx)
            if r:
                out.append(r)
        except Exception:
            continue
    return ";".join(out)


def python_sanitize_inline_style(value: str | None, ctx: CssContext) -> str:
    """Sanitize one style="..." attribute body. Returns safe 'p:v;p:v' (possibly '').
    Never raises. HARD 4096-char cap BEFORE any normalization (DoS defense)."""
    try:
        if not value or len(value) > _CSS_INLINE_MAX:
            return ""
        return _css_written(_css_sanitize_declarations(value, ctx, _CSS_INLINE_DECLS))      # the core now: written
    except Exception:
        return ""


def _css_tokenize_rules(css: str) -> Iterator[_CssUnit]:
    """Yield top-level units, honoring strings/comments for brace matching:
       ('rule', selector, block)            qualified rule
       ('at',  at_keyword, prelude, block)  at-rule (block may be None)
    Unterminated string/comment/brace => stop cleanly (fail closed)."""
    i, n = 0, len(css)
    seg_start = 0
    while i < n:
        ch = css[i]
        if ch == "/" and i + 1 < n and css[i + 1] == "*":
            k = css.find("*/", i + 2)
            if k < 0:
                return
            if not css[seg_start:i].strip():
                seg_start = k + 2       # the core now: a comment in front of a rule is no part of its selector
            i = k + 2; continue
        if ch in "\"'":
            j = i + 1
            while j < n:
                if css[j] == "\\":
                    j += 2; continue
                if css[j] == ch:
                    break
                j += 1
            if j >= n:
                return
            i = j + 1; continue
        if ch == "@":
            j = i
            while j < n and css[j] not in "{;":
                if css[j] in "\"'":
                    q = css[j]; j += 1
                    while j < n and css[j] != q:
                        j += 2 if css[j] == "\\" else 1
                j += 1
            prelude = css[i:j]
            m = re.match(r"@([A-Za-z-]+)", prelude)
            at_kw = (m.group(1).lower() if m else "")
            if j < n and css[j] == ";":
                yield ("at", at_kw, prelude[len(at_kw) + 1:].strip(), None)
                i = j + 1; seg_start = i; continue
            if j < n and css[j] == "{":
                blk, end = _css_read_block(css, j)
                if blk is None:
                    return
                yield ("at", at_kw, prelude[len(at_kw) + 1:].strip(), blk)
                i = end; seg_start = i; continue
            return
        if ch == "{":
            sel = css[seg_start:i]
            blk, end = _css_read_block(css, i)
            if blk is None:
                return
            yield ("rule", sel.strip(), blk)
            i = end; seg_start = i; continue
        if ch == "}":
            i += 1; seg_start = i; continue
        i += 1


def _css_read_block(css: str, open_idx: int) -> tuple[str, int] | tuple[None, int]:
    """Given index of '{', return (inner_text, index_after_matching_'}') or (None, -1)
    if unterminated. Respects strings/comments and nested braces."""
    i, n = open_idx + 1, len(css)
    depth = 1
    start = i
    while i < n:
        ch = css[i]
        if ch == "/" and i + 1 < n and css[i + 1] == "*":
            k = css.find("*/", i + 2)
            if k < 0:
                return (None, -1)
            i = k + 2; continue
        if ch in "\"'":
            j = i + 1
            while j < n:
                if css[j] == "\\":
                    j += 2; continue
                if css[j] == ch:
                    break
                j += 1
            if j >= n:
                return (None, -1)
            i = j + 1; continue
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return (css[start:i], i + 1)
        i += 1
    return (None, -1)


_CSS_SEL_BAD = re.compile(r"(url\(|expression|javascript:|[<>{}\\])", re.I)
_CSS_PRELUDE_OK = re.compile(r"^[\w \t()\[\]:,.%/*+-]*$")


def _css_sanitize_selector(sel: str) -> str | None:
    """Return safe selector text or None (drop rule)."""
    sel = sel.strip()
    if not sel or len(sel) > _CSS_SELECTOR_MAX:
        return None
    if _CSS_SEL_BAD.search(sel):
        return None
    # the core now: no comment mark, a line break written as a space, and read whole on its own
    if "/*" in sel or "*/" in sel:
        return None
    sel = sel.replace("\n", " ").replace("\r", " ").replace("\f", " ")
    return None if _css_breaks_out(sel) else sel


def _css_sanitize_rules(css: str, ctx: CssContext, depth: int, counter: list[int]) -> str:
    out: list[str] = []
    for unit in _css_tokenize_rules(css):
        if counter[0] >= _CSS_SHEET_RULES:
            break
        counter[0] += 1
        try:
            if unit[0] == "rule":
                _, sel, blk = unit
                ssel = _css_sanitize_selector(sel)
                if ssel is None:
                    continue
                decls = _css_sanitize_declarations(blk, ctx, _CSS_SHEET_DECLS)
                if decls:
                    out.append("%s{%s}" % (ssel, decls))
            else:
                _, kw, prelude, blk = unit
                if kw in ("import", "charset", "namespace", "font-face",
                          "keyframes", "page", "font-feature-values",
                          "-webkit-keyframes", "-moz-keyframes"):
                    continue            # drop entirely
                if kw in ("media", "supports", "layer"):
                    if blk is None or depth >= _CSS_NEST_MAX:
                        continue
                    pre = prelude.strip()
                    if pre and (not _CSS_PRELUDE_OK.match(pre) or "url" in pre.lower()):
                        continue
                    if "/*" in pre or "*/" in pre or _css_breaks_out(pre):     # the core now
                        continue
                    inner = _css_sanitize_rules(blk, ctx, depth + 1, counter)
                    if inner:
                        out.append("@%s %s{%s}" % (kw, pre, inner))
                # any other at-rule: drop
        except Exception:
            continue
    return "".join(out)


def python_sanitize_css_stylesheet(css: str | None, ctx: CssContext) -> str:
    """Sanitize <style> text content. Returns safe CSS (possibly ''). Guarantees no
    '<'/'>' in output (so it can't break out of <style>). Never raises."""
    try:
        if not css:
            return ""
        if len(css) > _CSS_SHEET_MAX:
            css = css[:_CSS_SHEET_MAX]
        result = _css_sanitize_rules(css, ctx, 0, [0])
        return _css_written(result.replace("<", "").replace(">", ""))      # the core now: written
    except Exception:
        return ""


def _safe_url(val: str | None) -> str | None:
    if not val:
        return None
    v = _CTRL.sub("", val)
    return val if SAFE_URL.match(v) else None


# the core now: where an element dropped with all it holds ends (core/crates/mm-content/src/sanitize/dropped.rs).
# Python skipped each to the end tag that balanced its count of the tag. A browser ends a form at the first </form> in
# it, ignoring a form nested in it, and a button or select at one of its own nested in it, so the core follows its tree
# builder as far as that takes, and keeps to Python's end tag where what a browser does turns on what it doesn't follow.
SCOPE = ("template", "table", "object", "applet", "marquee")     # and a select, but in a select
INTEGRATION_POINTS = {"svg": ("foreignobject", "desc", "title"), "math": ("mi", "mo", "mn", "ms", "mtext",
                                                                          "annotation-xml")}
IMPLIED = {"dd", "dt", "li", "optgroup", "option", "p", "rb", "rp", "rt", "rtc"}
OPENS_NOTHING = {"area", "base", "basefont", "bgsound", "br", "col", "embed", "frame", "hr", "image", "img", "input",
                 "keygen", "link", "meta", "param", "source", "track", "wbr", "html", "head", "body", "frameset",
                 "caption", "colgroup", "tbody", "tfoot", "thead", "tr", "td", "th"}
HEADINGS = {"h1", "h2", "h3", "h4", "h5", "h6"}
CLOSES_P = {"address", "article", "aside", "blockquote", "center", "details", "dialog", "dir", "div", "dl", "fieldset",
            "figcaption", "figure", "footer", "header", "hgroup", "main", "menu", "nav", "ol", "p", "search", "section",
            "summary", "ul", "pre", "listing", "plaintext", "xmp", "li", "dd", "dt"} | HEADINGS
FORMATTING = {"a", "b", "big", "code", "em", "font", "i", "nobr", "s", "small", "strike", "strong", "tt", "u"}
SPECIAL = {"address", "article", "aside", "blockquote", "button", "center", "dd", "details", "dialog", "dir", "div",
           "dl", "dt", "fieldset", "figcaption", "figure", "footer", "form", "header", "hgroup", "iframe", "li",
           "listing", "main", "menu", "nav", "noembed", "noframes", "noscript", "ol", "p", "plaintext", "pre",
           "script", "search", "section", "style", "summary", "textarea", "title", "ul", "xmp"} | HEADINGS
OPEN_LIMIT = 256
# the core now: a browser breaks out of an <svg> or <math> at these, and a <font> with a color, face or size, but in
# one of their integration points.
BREAKOUT = {"b", "big", "blockquote", "body", "br", "center", "code", "dd", "div", "dl", "dt", "em", "embed", "head",
            "hr", "i", "img", "li", "listing", "menu", "meta", "nobr", "ol", "p", "pre", "ruby", "s", "small", "span",
            "strong", "strike", "sub", "sup", "table", "tt", "u", "ul", "var"} | HEADINGS
WITHIN, ENDS, ENDS_BEFORE = "within", "ends", "ends before"
COUNTED = "counted"     # where it ends is past telling: Python's end tag
# How a browser reads a start tag in an element of an <svg> or <math>: as foreign, as HTML (an HTML integration point),
# as HTML but <mglyph> and <malignmark> (a MathML text integration point), or as foreign but an <svg> (an
# <annotation-xml> that isn't an integration point).
PLAIN, HTML, TEXT, ANNOTATION = "plain", "html", "text", "annotation"
# What is open in a dropped form, button or select: ("wall", tag), the element's own tag nested in it, the same in an
# <svg> or <math>, or ("open", tag), any other element open in a form while nothing above is.
AGAIN, FOREIGN = ("again", ""), ("foreign", "")


def _is_point(wall: str) -> bool:
    return any(wall in points for points in INTEGRATION_POINTS.values())


def _in_foreign(inside: list[tuple[str, str]]) -> bool:
    return bool(inside) and inside[-1] in (("wall", "svg"), ("wall", "math"), ("wall", "annotation-xml"), FOREIGN)


def _blocks(open_: tuple[str, str]) -> bool:
    kind, wall = open_
    return kind == "wall" and (wall in SCOPE or wall == "select" or _is_point(wall))


def _last(inside: list[tuple[str, str]], pick) -> int | None:
    return next((at for at in range(len(inside) - 1, -1, -1) if pick(inside[at])), None)


def _attr(attrs: list[tuple[str, str | None]], name: str) -> str | None:
    """The first value of the attribute `name`, as a browser keeps the first of two."""
    return next(((value or "") for attr, value in attrs if attr == name), None)


def _breaks_out(name: str, attrs: list[tuple[str, str | None]]) -> bool:
    return name in BREAKOUT or (name == "font" and any(attr in ("color", "face", "size") for attr, _ in attrs))


def _leave_foreign(inside: list[tuple[str, str]]) -> bool:
    """Breaks out of the <svg>s and <math>s open last; whether the tag is HTML's now. In an <annotation-xml> the core
    stops, and reads the tag as foreign."""
    while inside and inside[-1] in (("wall", "svg"), ("wall", "math"), FOREIGN):
        inside.pop()
    return not _in_foreign(inside)


def _foreign_element(name: str, math: bool, attrs: list[tuple[str, str | None]]) -> tuple[str, bool, str]:
    """An element of a dropped <svg> or <math>: its name, whether it is a <math>'s, and how a start tag in it reads."""
    if not math and name in ("foreignobject", "desc", "title"):
        return name, math, HTML
    if math and name in ("mi", "mo", "mn", "ms", "mtext"):
        return name, math, TEXT
    if math and name == "annotation-xml":
        encoding = _attr(attrs, "encoding") or ""
        html = re.fullmatch(r"text/html|application/xhtml\+xml", encoding, re.I | re.A)
        return name, math, HTML if html else ANNOTATION
    return name, math, PLAIN


def _hides(attrs: list[tuple[str, str | None]]) -> bool:
    """the core now: whether an element's attributes may hide what it holds, which it would lose unwrapped."""
    return any(attr in ("hidden", "style") for attr, _ in attrs)


def _shows_fallback(attrs: list[tuple[str, str | None]]) -> bool:
    """the core now: whether a browser shows an <object>'s fallback in the frame, which loads no object."""
    kind = _attr(attrs, "type")
    if _hides(attrs) or (kind is not None and re.match("image/", kind, re.I | re.A)):
        return False
    data = _attr(attrs, "data")
    if data is None:
        return True
    data = data.strip("".join(map(chr, range(0x21)))).translate(dict.fromkeys(map(ord, "\t\n\r")))
    found = scheme(data)    # an about: page or the document itself with a fragment is a frame of its own
    return not data.startswith("#") if found is None else found in ("http", "https", "data", "cid", "javascript", "blob")


def _open_foreign(tag: str, inside: list[tuple[str, str]], name: str, self_closing: bool,
                  attrs: list[tuple[str, str | None]]) -> bool:
    if name in ("svg", "math"):
        if not self_closing:
            inside.append(("wall", name))
        return True
    if not _in_foreign(inside):
        return False
    if _breaks_out(name, attrs):    # the core now
        return not _leave_foreign(inside)
    within = next((wall for kind, wall in reversed(inside) if kind == "wall" and wall in ("svg", "math")), None)
    if self_closing:
        return True
    if name in INTEGRATION_POINTS.get(within, ()):
        inside.append(("wall", name))
    elif name == tag:
        inside.append(FOREIGN)
    return True


def _close_foreign(tag: str, inside: list[tuple[str, str]], name: str) -> bool:
    if name in ("p", "br") and _in_foreign(inside):     # the core now
        return not _leave_foreign(inside)
    for at in range(len(inside) - 1, -1, -1):
        kind, wall = inside[at]
        if kind == "wall" and (wall in ("svg", "math") or _is_point(wall)):
            open_ = wall
        elif kind == "foreign":
            open_ = tag
        else:
            return False
        if open_ == name:
            del inside[at:]
            return True
    return False


def _close_wall(inside: list[tuple[str, str]], name: str) -> bool:
    at = _last(inside, lambda open_: open_ == ("wall", name))
    if at is None:
        return False
    after = inside[at + 1:]
    if name == "template" or (name == "table" and ("wall", "template") not in after) \
            or (name != "table" and not any(map(_blocks, after))):
        del inside[at:]
    return True


def _select_or_input(inside: list[tuple[str, str]], name: str) -> None:
    at = _last(inside, lambda open_: open_ == ("wall", "select"))
    if at is not None and not any(map(_blocks, inside[at + 1:])):
        del inside[at:]
    elif name == "select":
        inside.append(("wall", "select"))


def _pop_implied(inside: list[tuple[str, str]], keep: str) -> None:
    while inside and inside[-1][0] == "open" and inside[-1][1] != keep and inside[-1][1] in IMPLIED:
        inside.pop()


def _reach(inside: list[tuple[str, str]]) -> int | str:
    """Where a browser finds the dropped element's own tag nested in it, or "root", or "blocked"."""
    for at in range(len(inside) - 1, -1, -1):
        if inside[at] == AGAIN:
            return at
        if _blocks(inside[at]):
            return "blocked"
    return "root"


def _control_start(tag: str, inside: list[tuple[str, str]], name: str, self_closing: bool,
                   attrs: list[tuple[str, str | None]]) -> str:
    if _open_foreign(tag, inside, name, self_closing, attrs):
        return WITHIN
    if tag == "button" and name in ("select", "input"):
        _select_or_input(inside, name)
        return WITHIN
    if name in SCOPE:
        inside.append(("wall", name))
        return WITHIN
    if name == tag:
        reach = _reach(inside)
        if tag == "button" and reach != "blocked":
            return WITHIN
        if reach == "root":
            return ENDS
        if reach == "blocked":
            inside.append(AGAIN)
        else:
            del inside[reach:]
        return WITHIN
    if tag == "select" and name == "input":
        reach = _reach(inside)
        if reach == "root":
            return ENDS_BEFORE
        if reach != "blocked":
            del inside[reach:]
    return WITHIN


def _control_end(tag: str, inside: list[tuple[str, str]], name: str) -> str:
    if _close_foreign(tag, inside, name):
        return WITHIN
    if name == tag:
        reach = _reach(inside)
        if reach == "root":
            return ENDS
        if reach != "blocked":
            del inside[reach:]
        return WITHIN
    _close_wall(inside, name)
    return WITHIN


class _Dropped:
    """the core now: an element dropped with all it holds, to where the core ends it."""

    def __init__(self, tag: str, attrs: list[tuple[str, str | None]]):
        self.tag = tag
        self.kind = {"head": "head", "button": "control", "select": "control", "form": "form", "svg": "foreign",
                     "math": "foreign"}.get(tag, "counted")
        self.depth = 1          # Python's count of the tag
        self.templates = 0      # how deep in <template>s in a head
        self.inside: list[tuple[str, str]] = []
        self.lost = False       # whether what is open in a form is past telling
        # what is open in an <svg> or <math>, the root first
        self.open: list[tuple[str, bool, str]] = [_foreign_element(tag, tag == "math", attrs)]

    def foreign(self) -> bool:
        if self.kind in ("counted", "foreign"):
            return self.tag in ("svg", "math")
        return self.kind != "head" and _in_foreign(self.inside)

    def bare_head(self) -> bool:
        return self.kind == "head" and not self.templates

    def start(self, name: str, self_closing: bool, attrs: list[tuple[str, str | None]]) -> str:
        counts = not (self.foreign() and self_closing)
        if self.kind == "head":
            if name == "template":
                self.templates += 1
            elif not self.templates and name not in HEAD_HOLDS:
                return ENDS_BEFORE
            return WITHIN
        if name == self.tag and counts:
            self.depth += 1
        if self.kind == "counted":
            return WITHIN
        if self.kind == "foreign":
            return self._next(self._foreign_start(name, self_closing, attrs))
        if self.kind == "control":
            step = _control_start(self.tag, self.inside, name, self_closing, attrs)
            if step != WITHIN:
                return step
        else:
            self._form_start(name, self_closing, attrs)
        return WITHIN if len(self.inside) <= OPEN_LIMIT else self._next(COUNTED)

    def end(self, name: str) -> str:
        if self.kind == "head":
            if name == "template" and self.templates:
                self.templates -= 1
            elif name in ("head", "body", "html", "br") and not self.templates:
                return ENDS
            return WITHIN
        if name == self.tag:
            self.depth = max(self.depth - 1, 0)
        if self.kind == "counted":
            return ENDS if name == self.tag and not self.depth else WITHIN
        if self.kind == "foreign":
            return self._next(self._foreign_end(name))
        if self.kind == "control":
            return _control_end(self.tag, self.inside, name)
        return self._next(self._form_end(name))

    def _next(self, step: str) -> str:
        """Past telling, the element goes on to the end tag that ends it in Python's count."""
        if step != COUNTED:
            return step
        if not self.depth:
            return ENDS
        self.kind, self.inside, self.open = "counted", [], []
        return WITHIN

    def _foreign_start(self, name: str, self_closing: bool, attrs: list[tuple[str, str | None]]) -> str:
        """the core now: a start tag in a dropped <svg> or <math>, where a browser breaks out to HTML."""
        _, math, kind = self.open[-1]
        html = kind == HTML or (kind == TEXT and name not in ("mglyph", "malignmark")) \
            or (kind == ANNOTATION and name == "svg")
        if html and name not in ("svg", "math"):
            return COUNTED      # HTML in an integration point, which the core doesn't follow
        if not html and _breaks_out(name, attrs):
            return self._break_out()
        if not self_closing:
            self.open.append(_foreign_element(name, name == "math" if html else math, attrs))
        return COUNTED if len(self.open) > OPEN_LIMIT else WITHIN

    def _foreign_end(self, name: str) -> str:
        if name in ("p", "br"):
            return self._break_out()
        at = _last(self.open, lambda open_: open_[0] == name)
        if at == 0:
            return ENDS
        if at is not None:
            del self.open[at:]
        return WITHIN

    def _break_out(self) -> str:
        while self.open and self.open[-1][2] in (PLAIN, ANNOTATION):
            self.open.pop()
        return COUNTED if self.open else ENDS_BEFORE

    def _last_open(self, pick) -> int | None:
        return _last(self.inside, lambda open_: open_[0] == "open" and pick(open_[1]))

    def _form_start(self, name: str, self_closing: bool, attrs: list[tuple[str, str | None]]) -> None:
        inside = self.inside
        if _open_foreign("form", inside, name, self_closing, attrs):
            return
        if name in ("select", "input"):
            _select_or_input(inside, name)
            return
        if name in SCOPE:
            inside.append(("wall", name))
            return
        if name == "form":
            if ("wall", "template") in inside:
                inside.append(AGAIN)
            return
        if not all(kind == "open" for kind, _ in inside):
            return
        if name in ("a", "nobr", "button"):
            at = self._last_open(lambda open_: open_ == name)
            if at is not None:
                self._close_through(at, name != "button")
        elif name in CLOSES_P:
            p = self._last_open(lambda open_: open_ == "p")
            button = self._last_open(lambda open_: open_ == "button")
            if p is not None and (button is None or button < p):
                _pop_implied(inside, "p")
                self._close_through(p, False)
        if name in HEADINGS and inside and inside[-1][0] == "open" and inside[-1][1] in HEADINGS:
            inside.pop()
        if name not in OPENS_NOTHING:
            inside.append(("open", name))

    def _close_through(self, at: int, formatting: bool) -> None:
        after = self.inside[at + 1:]
        if (formatting and after) or any(kind == "open" and open_ in FORMATTING for kind, open_ in after):
            self.lost = True
        else:
            del self.inside[at:]

    def _form_end(self, name: str) -> str:
        inside = self.inside
        if _close_foreign("form", inside, name):
            return WITHIN
        if name == "form":
            if ("wall", "template") in inside:
                reach = _reach(inside)
                if isinstance(reach, int):
                    del inside[reach:]
                return WITHIN
            _pop_implied(inside, "")
            if (not inside and not self.lost) or not self.depth:
                return ENDS
            return COUNTED      # something is left open: Python's end tag
        if not _close_wall(inside, name) and all(kind == "open" for kind, _ in inside):
            _pop_implied(inside, name)
            heading = name in HEADINGS
            at = self._last_open(lambda open_: open_ == name or (heading and open_ in HEADINGS))
            if at is None:
                return WITHIN
            if name in FORMATTING:
                self._close_through(at, True)
                return WITHIN
            stops = {"button"} if name == "p" else {"ol", "ul"} if name == "li" else set() if name in SPECIAL \
                else SPECIAL
            if not any(kind == "open" and open_ in stops for kind, open_ in inside[at + 1:]):
                self._close_through(at, False)
        return WITHIN


_FOLD_OPEN = '<details class="mm-quote"><summary>··· quoted text</summary>'
_FOLD_CLOSE = "</details>"


class _San(HTMLParser):
    def __init__(self, load_images: bool, fold: bool = True):
        super().__init__(convert_charrefs=True)
        self.out: list[str] = []
        self.load_images = load_images
        self.fold = fold
        self.blocked_images = 0
        self.blocked_links = 0
        self._dropped: _Dropped | None = None    # the core now: in place of a depth and tag to skip to
        self._bq_depth = 0      # blockquote nesting depth
        self._folded = False    # have we wrapped the trailing quote chain in a <details> yet
        self._has_content = False  # any visible text seen before the first top-level quote
        self.blocked_css_urls = 0  # remote url() blocked in CSS while load_images=False
        self._in_style = 0      # inside a <style> being captured
        self._style_buf: list[str] = []    # buffered raw CSS text
        self._raw = False           # the core now: inside raw text, which only its end tag ends
        # the core now: an <xml> is read as any element, and taken back at the end tag that balances Python's count.
        self._xml_depth = 0
        self._xml_before: tuple | None = None

    def _before(self) -> tuple:
        return (len(self.out), self.blocked_images, self.blocked_links, self.blocked_css_urls, self._bq_depth,
                self._folded, self._has_content)

    def _go_back(self, before: tuple) -> None:
        written, self.blocked_images, self.blocked_links, self.blocked_css_urls, self._bq_depth, self._folded, \
            self._has_content = before
        del self.out[written:]
        self._dropped, self._raw, self._in_style, self._style_buf = None, False, 0, []

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        tag = tag.lower()
        self._raw = tag in self.CDATA_CONTENT_ELEMENTS + self.RCDATA_CONTENT_ELEMENTS    # the core now
        if tag == "xml" and self._xml_depth:    # the core now
            self._xml_depth += 1
        if tag == "style" and self._dropped and self._dropped.bare_head():     # the core now: a head's sheet
            self._in_style = 1
            self._style_buf = []
            return
        if self._dropped:                                                       # the core now
            step = self._dropped.start(tag, False, attrs)
            if step == WITHIN:
                return
            self._dropped = None
            if step == ENDS:
                return
        if tag in DROP_VOID:
            return  # drop the tag; it has no content/close so don't enter skip mode
        if tag == "style":
            self._in_style = 1
            self._style_buf = []
            return                       # emit on close, after sanitizing the CSS
        # the core now: a browser shows a <noscript>'s content, as the frame runs no script, an <object>'s fallback, as
        # it loads no object, and an <xml>'s, where no attribute may hide it.
        if (tag == "noscript" and not _hides(attrs)) or (tag == "object" and _shows_fallback(attrs)):
            return
        if tag == "xml" and not _hides(attrs):
            if not self._xml_depth:
                self._xml_depth, self._xml_before = 1, self._before()
            return
        if tag in DROP_WITH_CONTENT:
            self._dropped = _Dropped(tag, attrs)
            return
        if tag not in ALLOWED:
            return  # unwrap: drop the tag, keep its text content
        # Reading comfort: fold the quoted reply chain. Replies put the quote at the end, so the
        # FIRST top-level <blockquote> (+ everything after) goes behind a pure-CSS <details> toggle.
        # Only fold when real content precedes it (don't fold a message that's ALL quote).
        if tag == "blockquote" and self.fold and self._bq_depth == 0 and not self._folded and self._has_content:
            self.out.append(_FOLD_OPEN)
            self._folded = True
        if tag == "blockquote":
            self._bq_depth += 1
        clean = self._clean_attrs(tag, attrs)
        self.out.append("<" + tag + clean + ("/>" if tag in VOID else ">"))

    def handle_startendtag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        self.handle_starttag(tag, attrs)
        if tag.lower() not in VOID:
            self.handle_endtag(tag)

    def handle_endtag(self, tag: str) -> None:
        tag = tag.lower()
        self._raw = False       # the core now
        if tag == "xml" and self._xml_depth:    # the core now: a closed <xml> goes with all it holds
            self._xml_depth -= 1
            if not self._xml_depth:
                self._go_back(self._xml_before)
                return
        if tag == "style" and self._in_style:   # the core now: one in a dropped element reaches it
            css = python_sanitize_css_stylesheet("".join(self._style_buf), self)
            if css:
                self.out.append("<style>" + css + "</style>")
            self._in_style = 0
            self._style_buf = []
            return
        if self._dropped:       # the core now
            step = self._dropped.end(tag)
            if step == WITHIN:
                return
            self._dropped = None
            if step == ENDS:
                return
        if tag in ALLOWED and tag not in VOID:
            self.out.append("</" + tag + ">")
            if tag == "blockquote" and self._bq_depth > 0:
                self._bq_depth -= 1

    def handle_data(self, data: str) -> None:
        if self._in_style:
            self._style_buf.append(data)
            return                       # never escape/measure buffered CSS
        if self._dropped and self._dropped.bare_head() and not self._raw:  # the core now
            body = data.lstrip("\t\n\f\r ")
            if body:
                self._dropped = None
                data = body
        if self._dropped:
            return
        if data.strip() and self._bq_depth == 0 and not self._folded:
            self._has_content = True   # real text before the first quote -> there's something to fold under
        self.out.append(escape(data, quote=False))

    def handle_comment(self, data: str) -> None:
        return  # drop comments (conditional comments, hidden payloads)

    def _clean_attrs(self, tag: str, attrs: list[tuple[str, str | None]]) -> str:
        allowed = ATTRS.get("*", set()) | ATTRS.get(tag, set())
        urlattr = URL_ATTR.get(tag)
        parts: list[str] = []
        for name, val in attrs:
            name = (name or "").lower()
            if name == "style":
                # keep a SANITIZED style= (rich newsletters); hard 8192 raw cap (DoS — this
                # path skips the generic attr-length cap below). sanitize_inline_style never raises.
                if val is not None and len(val) <= 8192:
                    css = python_sanitize_inline_style(val, self)
                    if css:
                        parts.append('style="%s"' % escape(css, quote=True))
                continue
            if name.startswith("on") or name in ("srcset", "background",
                                                  "formaction", "xlink:href", "src", "href"):
                # handle href/src explicitly below; drop on*, srcset, etc.
                if name not in ("href", "src"):
                    continue
            if name not in allowed:
                continue
            if name == urlattr:
                if tag == "img":
                    if val and _DATA_IMG.match(val):
                        if not self.load_images:
                            self.blocked_images += 1
                            continue
                        parts.append('src="%s"' % escape(val, quote=True))
                        continue
                    safe = _safe_url(val) if val and val.lower().lstrip().startswith(("http", "cid")) else None
                    # remote http(s) image: block unless load_images
                    if safe and not self.load_images:
                        self.blocked_images += 1
                        continue
                    if not safe:
                        continue
                    parts.append('src="%s"' % escape(safe, quote=True))
                    continue
                else:  # a href
                    safe = _safe_url(val)
                    if not safe:
                        self.blocked_links += 1
                        continue
                    parts.append('href="%s"' % escape(safe, quote=True))
                    continue
            # plain allowlisted attribute
            v = "" if val is None else val
            if len(v) > 2048 or _BAD_VAL.search(v):
                continue  # drop CSS/script smuggled into color=/width= etc.
            parts.append('%s="%s"' % (name, escape(v, quote=True)))
        if tag == "a" and any(p.startswith("href=") for p in parts):
            parts.append('rel="noopener noreferrer nofollow" target="_blank"')
        return (" " + " ".join(parts)) if parts else ""

    def finish(self) -> str:
        """All of it, once fed and closed."""
        if self._in_style and self._style_buf:     # unclosed <style>: flush so the rest of the doc isn't swallowed
            css = python_sanitize_css_stylesheet("".join(self._style_buf), self)
            if css:
                self.out.append("<style>" + css + "</style>")
        out = "".join(self.out)
        if self._folded:
            out += _FOLD_CLOSE           # the fold wrapper opened mid-stream; close it at the end
        return out


def python_without_fold(html: str) -> str:
    """`html`, sanitized before replies stopped carrying the fold, without it: a draft's stored
    quote. sanitize closes the fold at the very end of what it returns."""
    head, opened, rest = html.partition(_FOLD_OPEN)
    if not opened:
        return html
    body, closed, after = rest.rpartition(_FOLD_CLOSE)
    return head + (body + after if closed else rest)


def python_sanitize(html: str | None, load_images: bool = False, fold: bool = True) -> tuple[str, dict[str, int]]:
    """Return (clean_html, info). Never raises on malformed input. `fold` is for reading: it puts a
    quoted chain behind a toggle the reader's stylesheet draws, which mail going out must not carry."""
    p = _San(load_images, fold)
    try:
        p.feed(html or "")
        p.close()
    except Exception:
        # parser blew up on something pathological — fail closed to escaped text
        return escape(html or "", quote=False), {"blocked_images": 0, "blocked_links": 0, "blocked_css_urls": 0}
    return p.finish(), {"blocked_images": p.blocked_images, "blocked_links": p.blocked_links,
                 "blocked_css_urls": getattr(p, "blocked_css_urls", 0)}


# ── reading each ─────────────────────────────────────────────────────────────────────────────────────────────────

NOTHING_BLOCKED = {"blocked_images": 0, "blocked_links": 0, "blocked_css_urls": 0}


class Ctx:
    """What a CSS sanitizer is handed: whether images load, and the count it adds each blocked url() to."""

    def __init__(self, load_images):
        self.load_images = load_images
        self.blocked_css_urls = 0


def unpaired(text):
    """`text` with each lone surrogate as U+FFFD. No Rust string holds a lone surrogate, so the core reads one as
    U+FFFD, and writes U+FFFD where a CSS escape names one; no browser could be sent either."""
    return "".join("\ufffd" if "\ud800" <= c <= "\udfff" else c for c in text)


def css_of(entry, css, load_images):
    """What a CSS sanitizer writes of `css`, and how many url() it blocked."""
    ctx = Ctx(load_images)
    return unpaired(entry(css, ctx)), ctx.blocked_css_urls


def assert_css_as_python_wrote_it(css, load_images=True):
    """`css` read as a style attribute and as a style sheet."""
    assert css_of(sanitizer.sanitize_inline_style, css, load_images) == \
        css_of(python_sanitize_inline_style, css, load_images), css
    assert css_of(sanitizer.sanitize_css_stylesheet, css, load_images) == \
        css_of(python_sanitize_css_stylesheet, css, load_images), css


def assert_html_as_python_wrote_it(html, load_images, fold=True):
    out, info = python_sanitize(html, load_images, fold)
    assert sanitizer.sanitize(html, load_images, fold) == (unpaired(out), info), html


def every_character():
    return (chr(c) for c in range(0x110000) if not 0xD800 <= c <= 0xDFFF)


@functools.cache
def near_letters():
    """Every character Python's lower-casing, upper-casing or ignored case leads to or from an ASCII letter: a dotted
    capital I and a dotless small i match `i`, a long s `s` and the Kelvin sign `k`, and lower-casing a dotted capital
    I writes two characters."""
    letters = set(string.ascii_letters)
    folds = re.compile("[a-z]", re.I)
    near = [c for c in every_character() if letters & set(c.lower() + c.upper() + c.casefold()) or folds.fullmatch(c)]
    assert {"\u0130", "\u0131", "\u017f", "\u212a", "\ufb00"} <= set(near)
    return near


def written_otherwise(text, near):
    """`text` with each of its ASCII letters in turn written as each character in `near`."""
    for at, letter in enumerate(text):
        if letter in string.ascii_letters:
            for c in near:
                yield text[:at] + c + text[at + 1:]


# ── the CSS sanitizer, for any text at all ───────────────────────────────────────────────────────────────────────

def test_the_caps_are_the_ones_python_had():
    assert (mailmind_leaves.CSS_INLINE_MAX, mailmind_leaves.CSS_DECL_VALUE_MAX, mailmind_leaves.CSS_PROP_MAX,
            mailmind_leaves.CSS_INLINE_DECLS, mailmind_leaves.CSS_SHEET_MAX, mailmind_leaves.CSS_SHEET_RULES,
            mailmind_leaves.CSS_SHEET_DECLS, mailmind_leaves.CSS_NEST_MAX, mailmind_leaves.CSS_SELECTOR_MAX,
            mailmind_leaves.CSS_URL_ARG_MAX) == \
        (_CSS_INLINE_MAX, _CSS_DECL_VAL_MAX, _CSS_PROP_MAX, _CSS_INLINE_DECLS, _CSS_SHEET_MAX, _CSS_SHEET_RULES,
         _CSS_SHEET_DECLS, _CSS_NEST_MAX, _CSS_SELECTOR_MAX, _CSS_URL_ARG_MAX)


# Every character Python takes for a space (`str.isspace`, `\s`) or the sanitizer for a control: none lies past U+3000,
# as test_every_character_reads_in_a_declaration_as_python_read_it goes on to show.
SPACES = sorted({c for c in map(chr, range(0x3001)) if c.isspace() or re.fullmatch(r"\s", c) or _CTRL.fullmatch(c)})
PROPERTIES = ["color", "background", "background-image", "list-style", "list-style-image", "position", "width",
              "height", "min-height", "max-height", "display", "font-family", "COLOR", " Position ", "\\63olor",
              "colo\\72 ", "-moz-binding", "behavior", "x-unknown"]
CSS_WORDS = [
    *PROPERTIES,
    ":", ";", "{", "}", "(", ")", "[", "]", '"', "'", "\\", "/*", "*/", "/", "*", ",", "!important", "@", "&{", "<", ">",
    "</style", "<style", "@media", "@MEDIA", "@import", "@font-face", "@supports", "@layer", "@page", "@charset",
    "@namespace", "@keyframes", "@-webkit-keyframes", "screen", "(min-width:1px)", "and", "p", ".a", "#b", "a:hover",
    "[x]", "td>p", "p q", "url(", "URL(", "https://e.example.test/a.png", "HTTPS://e.example.test", "http:",
    "data:image/png;base64,AA", "data:image/svg+xml,x", "data:text/html,x", "javascript:", "vbscript:", "cid:x",
    "mailto:a", "//e.example.test/", "red", "#fff", "1px", "100vh", "50%", "vmin", "dvh", "VH", "\u017fvh",
    "vm\u0130n", "fixed", "relative", "static", "inherit", "expression", "expression(", "behavior:", "binding:",
    "var(", "attr(", "image-set(", "env(", "cross-fade(", "paint(", "rgba(0,0,0,.2)", "translate(1px)", "x", "0",
    "\\75", "\\72 ", "\\6c", "\\28", "\\29", "\\22", "\\27", "\\3c", "\\5c", "\\0", "\\D800", "\\110000", "\\/",
    "\\*", "\\a", "\\A ", "\\ffffff", "\\2f", "\\2a", "\u0130", "\u0131", "\u017f", "\u212a", "\u212b", "\u03a3", "\xdf",
    "\xe9", "\U0001f600", "\x00", "\r",
]
hex_escapes = st.builds("\\{}{}".format, st.text("0123456789abcdefABCDEF", min_size=1, max_size=7),
                        st.sampled_from(["", " ", "\t", "\n", "\r", "\r\n", "\x0c", "x", "g"]))
css_text = st.lists(st.one_of(st.sampled_from(CSS_WORDS), st.sampled_from(SPACES), hex_escapes,
                              st.characters().map("\\".__add__), st.text(max_size=3)), max_size=40).map("".join)
declarations = st.lists(st.builds("{}:{}".format, st.sampled_from(PROPERTIES) | css_text, css_text),
                        max_size=8).map(";".join)
selectors = st.sampled_from(["p", ".a", "td p", "a:hover", "*", "p,q", "[x='y']", "a /* c */ b", ""]) | css_text
preludes = st.sampled_from(["", "screen", "(min-width:600px)", "print and (color)", "url(x)", "a/b", "x;y"]) | css_text
rules = st.recursive(
    st.builds("{}{{{}}}".format, selectors, declarations),
    lambda inner: st.builds("@{} {}{{{}}}".format,
                            st.sampled_from(["media", "supports", "layer", "MEDIA", "font-face", "page", "x"]),
                            preludes, st.lists(inner, max_size=3).map("".join)),
    max_leaves=10)
sheets = st.lists(rules | css_text, max_size=6).map("".join)


@settings(max_examples=2000, deadline=None)
@given(css_text | declarations, st.booleans())
def test_any_style_text_is_written_as_python_wrote_it(css, load_images):
    assert_css_as_python_wrote_it(css, load_images)


@settings(max_examples=2000, deadline=None, suppress_health_check=[HealthCheck.too_slow])
@given(sheets, st.booleans())
def test_any_style_sheet_is_written_as_python_wrote_it(css, load_images):
    assert_css_as_python_wrote_it(css, load_images)


@settings(max_examples=2000, deadline=None, suppress_health_check=[HealthCheck.too_slow])
@given(css_text | declarations | sheets, st.booleans())
def test_whatever_css_is_written_a_browser_reads_as_written(css, load_images):
    """Neither a style attribute nor a style sheet the sanitizer writes opens or closes a comment, or reads otherwise."""
    assert_reads_as_written(sanitizer.sanitize_inline_style(css, Ctx(load_images)))
    assert_reads_as_written(sanitizer.sanitize_css_stylesheet(css, Ctx(load_images)))


# A pad and how many characters of a declaration's value each one leaves once comments, escapes and spaces are read.
PADS = [("a", 1), ("\xe9", 1), ("\U0001f600", 1), ("\\61", 1), ("\\61 ", 1), ("x/**/", 1), ("b c", 3),
        ("\u3000d", 2), ("\x1ce", 2)]


def padded(start, pad, length, end=""):
    """`start`, `pad` over and over, then `end`: `length` characters in all."""
    room = max(length - len(start) - len(end), 0)
    return start + (pad * room)[:room] + end


@settings(max_examples=300, deadline=None)
@given(st.integers(-3, 3), st.sampled_from([pad for pad, _ in PADS] + [" ", "\u3000", ";"]), st.booleans())
def test_a_style_attribute_at_the_edge_of_its_length(off, pad, load_images):
    assert_css_as_python_wrote_it(padded("color:red;font-family:x", pad, _CSS_INLINE_MAX + off), load_images)


@settings(max_examples=300, deadline=None)
@given(st.integers(-4, 4), st.sampled_from(PADS), st.sampled_from(["font-family:", "width:", "background:url(http:"]),
       st.booleans())
def test_a_value_at_the_edge_of_its_length(off, pad, start, load_images):
    pad, width = pad
    value = pad * ((_CSS_DECL_VAL_MAX + off) // width) + "a" * ((_CSS_DECL_VAL_MAX + off) % width)
    declaration = start + value + (")" if "(" in start else "")
    assert_css_as_python_wrote_it(declaration, load_images)
    assert_css_as_python_wrote_it("p{" + declaration + "}", load_images)


@settings(max_examples=300, deadline=None)
@given(st.integers(-3, 3), st.sampled_from(SPACES))
def test_a_value_escapes_decode_past_the_length_they_are_read_to(off, space):
    """Decoding escapes keeps twice a value's length: spaces past it go, with whatever they hid."""
    declaration = "font-family:\\61" + space * (2 * _CSS_DECL_VAL_MAX + off) + "b"
    assert_css_as_python_wrote_it(declaration)
    assert_css_as_python_wrote_it("p{" + declaration + "}")


@settings(max_examples=300, deadline=None)
@given(st.sampled_from([_CSS_INLINE_DECLS, _CSS_SHEET_DECLS]).flatmap(
    lambda cap: st.lists(st.sampled_from(["color:red", "", " ", "x", "width:1vh", "font-family:a"]),
                         min_size=cap - 3, max_size=cap + 3)))
def test_declarations_at_the_edge_of_their_count(declarations):
    assert_css_as_python_wrote_it(";".join(declarations))
    assert_css_as_python_wrote_it("p{" + ";".join(declarations) + "}")


@settings(max_examples=200, deadline=None)
@given(st.integers(-3, 3), st.sampled_from([("p{color:red}", 1), ("p{}", 1), ("@import x;", 1), ("}", 0),
                                            ("@media x{p{color:red}}", 2), ("@font-face{color:red}", 1)]))
def test_rules_at_the_edge_of_their_count(off, rule):
    rule, units = rule
    count = (_CSS_SHEET_RULES + off) // max(units, 1)
    assert_css_as_python_wrote_it(rule * count + "q{color:blue}")


@settings(max_examples=100, deadline=None)
@given(st.integers(0, _CSS_NEST_MAX + 3), st.sampled_from(["media", "supports", "layer", "MEDIA", "page"]))
def test_rules_at_the_edge_of_their_nesting(depth, keyword):
    assert_css_as_python_wrote_it(f"@{keyword} x{{" * depth + "p{color:red}" + "}" * depth)


@settings(max_examples=300, deadline=None)
@given(st.integers(-15, 15), st.sampled_from([pad for pad, _ in PADS] + [" ", "\u3000", "}", "{", "/"]))
def test_a_style_sheet_at_the_edge_of_its_length(off, pad):
    assert_css_as_python_wrote_it(padded("p{color:red}", pad, _CSS_SHEET_MAX + off, "q{color:blue}"))


@settings(max_examples=200, deadline=None)
@given(st.integers(-3, 3), st.sampled_from(["a", "\xe9", "\U0001f600", " ", "a b", "\u3000"]))
def test_a_selector_at_the_edge_of_its_length(off, pad):
    assert_css_as_python_wrote_it(padded(" x", pad, _CSS_SELECTOR_MAX + off, " ") + "{color:red}")


# ── the CSS sanitizer, character by character ────────────────────────────────────────────────────────────────────

@pytest.mark.parametrize("declarations", [
    "font-family:a{c}b;width:1{c}vh",
    "background:url({c}http:x);color:expression{c}(1)",
])
def test_every_character_reads_in_a_declaration_as_python_read_it(declarations):
    for c in every_character():
        css = declarations.format(c=c)
        assert css_of(sanitizer.sanitize_inline_style, css, True) == \
            css_of(python_sanitize_inline_style, css, True), hex(ord(c))


def test_every_character_reads_in_a_rule_as_python_read_it():
    """A selector is stripped of what Python took for spaces, and an at-rule's condition holds word characters."""
    for c in every_character():
        css = f"@media a{c}b{{q{{color:red}}}}{c}r{{color:red}}"
        assert css_of(sanitizer.sanitize_css_stylesheet, css, True) == \
            css_of(python_sanitize_css_stylesheet, css, True), hex(ord(c))


# Each holds a word the sanitizer looks for, ignoring case, or a name it compares once lower-cased.
DECLARATIONS_NAMING_WORDS = [
    "font-family:expression(1)", "font-family:javascript:x", "font-family:vbscript:x", "font-family:behaviour:x",
    "font-family:-moz-binding", "font-family:binding:x", "font-family:@import", "font-family:@charset",
    "font-family:@namespace", "font-family:image-set(x)", "width:var(x)", "width:env(x)", "width:attr(x)",
    "width:cross-fade(x)", "width:element(x)", "width:paint(x)", "width:1vh", "width:1vmin", "width:1vmax",
    "width:1dvh", "width:1svw", "width:1lvw", "background:url(https://e.example.test/a.png)",
    "background:url(http:x)", "list-style:url(data:image/png;base64,AA)", "background-image:url(data:image/jpeg;x)",
    "background:url(cid:x)", "position:static", "position:relative", "display:block", "text-align:center",
]
SHEETS_NAMING_WORDS = [
    "@media screen{p{color:red}}", "@supports x{p{color:red}}", "@layer x{p{color:red}}", "@import x;p{color:red}",
    "@font-face{p{color:red}}", "p url(x){color:red}", "p expression{color:red}", "javascript:x{color:red}",
    "@media url{p{color:red}}",
]


def test_a_letter_in_a_word_the_css_sanitizer_looks_for_reads_as_python_read_it():
    near = near_letters()
    for css in itertools.chain(*(written_otherwise(d, near) for d in DECLARATIONS_NAMING_WORDS + SHEETS_NAMING_WORDS)):
        assert_css_as_python_wrote_it(css)


# ── the HTML sanitizer, on markup both parsers read alike ────────────────────────────────────────────────────────

RAW_TEXT = ["script", "title", "textarea", "xmp", "iframe", "noembed", "noframes"]       # and style
VOIDS = sorted(VOID | DROP_VOID | {"area", "track"})
CONTAINERS = sorted((ALLOWED - VOID) | (DROP_WITH_CONTENT - set(RAW_TEXT))
                    | {"blink", "o:p", "x-card", "body", "html", "option"})
URLS = ["https://e.example.test/a.png", "HTTP://e.example.test/", " https://e.example.test/", "java\tscript:alert(1)",
        "javascript:alert(1)", "mailto:ada@example.test", "cid:part1", "data:image/png;base64,AA",
        " data:image/gif;base64,AA", "data:image/svg+xml,x", "data:text/html,x", "", "x", "//e.example.test/",
        "\u3000https://e.example.test/", "http\u017f://e.example.test/"]
URL_ATTRIBUTES = {"href", "src", "srcset", "background", "formaction", "xlink:href"}
ATTRIBUTE_NAMES = sorted(ATTRS["*"] | URL_ATTRIBUTES | {"alt", "color", "style", "onclick", "onerror", "class", "id",
                                                         "rel", "target", "bgcolor", "border", "cellpadding",
                                                         "cellspacing", "face", "size"})
# Python's html.parser keeps a carriage return and a NUL that a browser's reading turns into a line feed and drops
# or replaces: core/crates/mm-content/tests/sanitize.rs pins those.
plain_text = st.text(st.characters(exclude_characters="\r\0"), max_size=10)


def _value(name):
    if name in URL_ATTRIBUTES:
        return st.sampled_from(URLS) | plain_text
    if name == "style":
        return css_text.map(lambda css: css.replace("\r", "").replace("\0", ""))
    return st.sampled_from(["red", "100", "center", "expression(1)", "javascript:x", "/*", "&{", "x" * 3000]) | plain_text


@st.composite
def attributes(draw):
    names = draw(st.lists(st.sampled_from(ATTRIBUTE_NAMES), unique=True, max_size=4))
    return "".join(f' {name}="{escape(draw(_value(name)))}"' for name in names)


def _element(tag, attributes, content):
    return f"<{tag}{attributes}>" if tag.lower() in VOIDS else f"<{tag}{attributes}>{content}</{tag}>"


texts = plain_text.map(lambda text: escape(text, quote=False)) | st.sampled_from([
    "&amp;", "&lt;", "&gt;", "&quot;", "&#39;", "&copy;", "&#169;", "&#xA9;", "&nbsp;", "&eacute;", "wrote:", " ",
    "\n", "<!-- a comment -->", "<!DOCTYPE html>"])
raw_text = st.text(st.characters(exclude_characters="\r\0<"), max_size=12)
raw_elements = (
    st.builds(lambda tag, attributes, text: f"<{tag}{attributes}>{text}</{tag}>",
              st.sampled_from(RAW_TEXT), attributes(), raw_text)
    | st.builds(lambda attributes, css: f"<style{attributes}>{css}</style>",
                attributes(), sheets.map(lambda css: css.replace("<", "").replace("\r", "").replace("\0", ""))))
tags = st.sampled_from(CONTAINERS + VOIDS).flatmap(lambda tag: st.sampled_from([tag, tag.upper()]))
documents = st.recursive(
    texts | raw_elements,
    lambda inner: st.builds(_element, tags, attributes(), st.lists(inner, max_size=4).map("".join))
    | st.lists(inner, min_size=2, max_size=4).map("".join),
    max_leaves=24)


@settings(max_examples=2000, deadline=None, suppress_health_check=[HealthCheck.too_slow])
@given(documents, st.booleans(), st.booleans())
def test_markup_both_read_alike_is_written_as_python_wrote_it(html, load_images, fold):
    assert_html_as_python_wrote_it(html, load_images, fold)


def test_every_character_reads_in_a_link_or_an_image_as_python_read_it():
    """Before its scheme, Python stripped controls and what `\\s` takes for a space."""
    probe = ('<a href="{c}https://e.example.test/">x</a><img src="{c}http://e.example.test/a.png">'
             '<img src="{c}data:image/png;base64,AA">')
    for batch in itertools.batched((c for c in every_character() if c not in "\r\0"), 1000):
        html = "".join(probe.format(c=escape(c)) for c in batch)
        if sanitizer.sanitize(html, True) != python_sanitize(html, True):
            for c in batch:
                assert_html_as_python_wrote_it(probe.format(c=escape(c)), True)


SOURCES_NAMING_SCHEMES = [
    ('<a href="{}">x</a>', "https://e.example.test/"), ('<a href="{}">x</a>', "http:x"),
    ('<a href="{}">x</a>', "mailto:ada@example.test"), ('<a href="{}">x</a>', "cid:x"),
    ('<img src="{}">', "https:x"), ('<img src="{}">', "cid:x"), ('<img src="{}">', "data:image/png;base64,AA"),
    ('<img src="{}">', "data:image/jpeg;x"), ('<img src="{}">', "data:image/webp;x"),
    ('<p title="{}">y</p>', "javascript:x"), ('<p title="{}">y</p>', "expression(x)"),
]


@pytest.mark.parametrize("load_images", [False, True])
def test_a_letter_in_a_scheme_the_sanitizer_allows_reads_as_python_read_it(load_images):
    near = near_letters()
    for tag, value in SOURCES_NAMING_SCHEMES:
        for written in written_otherwise(value, near):
            assert_html_as_python_wrote_it(tag.format(escape(written)), load_images)


@settings(max_examples=500, deadline=None)
@given(st.lists(st.sampled_from([_FOLD_OPEN, _FOLD_CLOSE, "<p>x</p>", "<details>", "y"]), max_size=6).map("".join))
def test_the_fold_comes_out_as_python_took_it_out(html):
    assert sanitizer.without_fold(html) == python_without_fold(html)


# ── the HTML sanitizer, on any markup at all ─────────────────────────────────────────────────────────────────────

# Pieces of a message meant to end, open or hide something, CSS's comment marks and square brackets among them.
HOSTILE = [
    "<script>", "</script>", "<SCRIPT>", "<script/>", "<style>", "</style>", "<style/>", "<title>", "</title>",
    "<textarea>", "</textarea>", "<xmp>", "</xmp>", "<iframe>", "</iframe>", "<noembed>", "</noembed>", "<noframes>",
    "<noscript>", "</noscript>", "<plaintext>", "<template>", "</template>", "<svg>", "</svg>", "<svg/>", "<math>",
    "</math>", "<foreignObject>", "<desc>", "<annotation-xml encoding=text/html>", "<mglyph>", "<object>",
    "</object>", "<embed>", "<head>", "</head>", "<select>", "</select>", "<option>", "<xml>", "</xml>",
    "<noscript hidden>", "<object data=x>", "<object type=image/png>", "<font color=red>", "<annotation-xml>",
    "<form action=https://e.example.test/>", "</form>", "<button>", "</button>", "<input>", "<base href=https://e.example.test/>", "<link rel=stylesheet href=//e.example.test/s>",
    "<meta http-equiv=refresh content='0;url=https://e.example.test/'>", "<body onload=alert(1)>",
    "<p>", "</p>", "<b>", "</b>", "<div>", "</div>", "<blockquote>", "</blockquote>", "<details>", "<summary>",
    "<table>", "<td>", "<br>", "<br/>", "</br>", "<img>", "<hr/>", "<font>", "<a>", "</a>", "<blink>", "<o:p>",
    "<", "</", ">", "/>", "<a", "<img", "<p", " ", "\t", "\n", "\r", "\x0c", "\0", "/", "=", '"', "'", "`",
    "<!--", "-->", "--!>", "<!-->", "<!", "<?", "<![CDATA[", "]]>", "<!DOCTYPE html>",
    "&", "&amp;", "&lt;", "&gt;", "&quot;", "&#0;", "&#1;", "&#x3c;", "&#60", "&lt", "&#128;", "&#xD800;",
    "&#x110000;", "\xa0", "\u2028", "\ufeff", "\ufffd",
    " onclick=alert(1)", " ONERROR=alert(1)", " onmouseover='x'", " href=", " src=", " style=", " srcset=",
    " xlink:href=", " formaction=", " background=", " title=", " color=", " width=", " class=", " id=", " rel=",
    " target=",
    "javascript:alert(1)", "JaVaScRiPt:x", "java\tscript:x", "java&#9;script:x", "&#106;avascript:x", "vbscript:x",
    "data:text/html,x", "data:image/svg+xml,x", "data:image/png;base64,AA", " data:image/gif;x",
    "https://e.example.test/a.png", "http://e.example.test/", "HTTPS://e.example.test/", " https://e.example.test/",
    "cid:part1", "mailto:ada@example.test", "//e.example.test/", "http\u017f://e.example.test/",
    "\u3000https://e.example.test/", "expression(1)",
    "color:red", ";", ":", "{", "}", "(", ")", "position:fixed", "position:static", "width:100vh", "height:50%",
    "background:url(https://t.example.test/b.png)", "background:url(data:image/png;base64,AA)",
    "background:url(javascript:x)", "list-style-image:url(cid:x)", "url(", "\\", "\\75", "\\72 ", "\\6c", "\\28",
    "\\22", "\\27", "\\3c", "\\5c", "\\0", "\\D800", "\\/", "\\a", "@media screen", "@import", "@font-face",
    "@supports", "@layer", "p", ".a", "font-family:", "expression", "behavior:", "-moz-binding", "var(", "image-set(",
    "&{", "\u0130", "\u0131", "\u017f", "\u212a", "\xe9", "\U0001f600",
    "*", "/*", "*/", "\\*", "\\2a", "\\2f", "//**/*", "[", "]", "a[title=", "]{",
]
hostile = st.lists(st.sampled_from(HOSTILE) | st.text("abcxyz ABC\xe9\u0130\u017f\u3000*/[]", max_size=4),
                   max_size=40).map("".join)


def read_by_a_browser(html):
    """The tags in `html`, and the text of each <style>, as html5ever's tokenizer reads them."""
    read = []
    for kind, name, attrs in mailmind_leaves.html_tokens(html):
        if kind == "start":
            read.append(("start", name, tuple(attrs)))
        elif kind == "end":
            read.append(("end", name))
        elif kind == "comment":
            read.append(("comment", name))
        elif read and read[-1][:2] == ("start", "style"):
            read.append(("style text", name))
    return read


class _PythonReading(HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.read = []

    def handle_starttag(self, tag, attrs):
        self.read.append(("start", tag, tuple((name, value or "") for name, value in attrs)))

    def handle_startendtag(self, tag, attrs):
        self.handle_starttag(tag, attrs)

    def handle_endtag(self, tag):
        self.read.append(("end", tag))

    def handle_comment(self, data):
        self.read.append(("comment", data))

    def handle_data(self, data):
        if self.read and self.read[-1][:2] == ("start", "style"):
            self.read.append(("style text", data))
        elif self.read and self.read[-1][0] == "style text":
            self.read[-1] = ("style text", self.read[-1][1] + data)


def read_by_python(html):
    """The tags in `html`, and the text of each <style>, as Python's html.parser reads them."""
    reading = _PythonReading()
    reading.feed(html)
    reading.close()
    return reading.read


def scheme(url):
    """The scheme a browser reads at the start of `url`, lower-cased, or None for a URL relative to the page's."""
    url = url.strip("".join(map(chr, range(0x21)))).translate(dict.fromkeys(map(ord, "\t\n\r")))
    found = re.match(r"([A-Za-z][A-Za-z0-9+.-]*):", url)
    return found.group(1).lower() if found else None


def raster_image(url):
    url = url.strip("".join(map(chr, range(0x21))))
    return re.match(r"data:image/(png|jpe?g|gif|webp|bmp);", url, re.I | re.A) is not None


def assert_fetches_nothing_unasked(css, load_images):
    """Each url() a browser reads in `css` is written whole, and names a raster image inline, or, once images are
    asked for, one on the web."""
    for at in re.finditer(r"url\(", css, re.I | re.A):
        written = re.match(r'url\("([^"\\]*)"\)', css[at.start():])
        assert written, css
        url = written.group(1)
        assert raster_image(url) or (load_images and scheme(url) in ("http", "https")), css


def assert_reads_as_written(css):
    """A browser reads `css` with the structure it was written with: no comment mark, line break or backslash, and
    each string, brace, parenthesis and square bracket closed by its own match. Otherwise it could read a later value's
    string as CSS that no check saw."""
    assert "/*" not in css and "*/" not in css, css
    assert not set(css) & set("\n\r\f\\"), css
    unquoted = re.sub(r"\"[^\"]*\"|'[^']*'", "", css)
    assert not set(unquoted) & set("\"'"), css
    while (shorter := re.sub(r"\{[^{}()\[\]]*\}|\([^{}()\[\]]*\)|\[[^{}()\[\]]*\]", "", unquoted)) != unquoted:
        unquoted = shorter
    assert not set(unquoted) & set("{}()[]"), css


def assert_safe(read, load_images, fold):
    for token in read:
        assert token[0] != "comment"
        if token[0] == "style text":
            assert "<" not in token[1]
            assert_fetches_nothing_unasked(token[1], load_images)
            assert_reads_as_written(token[1])
        if token[0] != "start":
            continue
        _, tag, attrs = token
        attrs = dict(attrs)
        assert tag in ALLOWED or tag == "style", tag
        allowed = set() if tag == "style" else ATTRS["*"] | ATTRS.get(tag, set()) | {"style"}
        if tag == "a" and "href" in attrs:
            allowed |= {"rel", "target"}
            assert (attrs.get("rel"), attrs.get("target")) == ("noopener noreferrer nofollow", "_blank")
        if tag == "details" and fold and "class" in attrs:
            allowed |= {"class"}
            assert attrs["class"] == "mm-quote"
        assert set(attrs) <= allowed, (tag, attrs)
        assert not any(name.startswith("on") for name in attrs)
        if "href" in attrs:
            assert scheme(attrs["href"]) in (None, "http", "https", "mailto", "cid"), attrs
        if "src" in attrs:
            assert load_images, attrs
            assert scheme(attrs["src"]) in (None, "http", "https", "cid") or raster_image(attrs["src"]), attrs
        if "style" in attrs:
            assert_fetches_nothing_unasked(attrs["style"], load_images)
            assert_reads_as_written(attrs["style"])


@settings(max_examples=2000, deadline=None)
@given(hostile, st.booleans(), st.booleans())
def test_whatever_a_message_holds_what_is_written_is_safe_and_reads_back_to_itself(html, load_images, fold):
    """Read back by a browser's tokenizer and by Python's parser alike: tags and attributes from the allowlist, no
    handler, no comment, no URL with a scheme the sanitizer doesn't allow, no remote image or url() unless images were
    asked for, and no style sheet a `<` could end. Sanitized again, it comes back as it went, the fold as it reads
    in mail going out. Near the caps, writing a url() in its quoted form can take a value past its cap, so the pieces
    keep well under them."""
    out, _ = sanitizer.sanitize(html, load_images, fold)
    read = read_by_a_browser(out)
    assert read == read_by_python(out)
    assert_safe(read, load_images, fold)
    plain_fold = _FOLD_OPEN.replace(' class="mm-quote"', "")
    assert sanitizer.sanitize(out, load_images, fold=False) == (out.replace(_FOLD_OPEN, plain_fold), NOTHING_BLOCKED)


# ── the edges ────────────────────────────────────────────────────────────────────────────────────────────────────

def test_nothing_is_sanitized_to_nothing():
    assert sanitizer.sanitize(None) == sanitizer.sanitize("") == ("", NOTHING_BLOCKED)
    assert sanitizer.sanitize_inline_style(None, Ctx(False)) == sanitizer.sanitize_css_stylesheet(None, Ctx(False)) == ""


def test_the_text_after_an_embed_is_kept():
    """<embed> has no end tag, so dropping it with all it held up to one dropped the rest of the message."""
    html = '<p>Before</p><embed src="https://e.example.test/x.swf" type="application/x-shockwave-flash"><p>After</p>'
    assert sanitizer.sanitize(html) == ("<p>Before</p><p>After</p>", NOTHING_BLOCKED)
    assert_html_as_python_wrote_it(html, load_images=False)


@pytest.mark.parametrize(("html", "written"), [
    ("<html><head><meta charset=utf-8><title>T</title><body><p>Hello</p>", "<p>Hello</p>"),
    ("<head><title>T</title><p>Hello", "<p>Hello"),
    ("<head>  \n Hello <b>x</b>", "Hello <b>x</b>"),
    ("<head><script>a</script>&nbsp;Hi", "\xa0Hi"),
    ("<head><title>a</head>b</title>c", "c"),
    ("<head><template><p>t</p></template><p>y", "<p>y"),
    ("<head><template></head><p>t</p></template>z", "z"),
    ("<head><noscript><p>n</p></noscript>after", "<p>n</p>after"),
    ("<head></p>Hello", "Hello"),
    ("<head><style>p{}</style></body>Hello", "Hello"),
    ("<head><head></head>Hello", "Hello"),
    ("<p>a<head><title>t</title>b", "<p>ab"),
    ("<head><title>T</title></head><body>B</body>", "B"),
])
def test_a_head_ends_where_a_browser_ends_it(html, written):
    """A message may leave its </head> out, and Python then dropped all after the <head>. A browser ends the head at
    the first tag that can't be in one, or at text, and Chromium shows the text of each as written here."""
    assert sanitizer.sanitize(html) == (written, NOTHING_BLOCKED)
    assert_html_as_python_wrote_it(html, load_images=False)


@pytest.mark.parametrize(("html", "written"), [
    ("<html><head><style>p{color:red}</style></head><body><p>x</p></body></html>", "<style>p{color:red}</style><p>x</p>"),
    ("<head><style>p{color:red}</style><p>x", "<style>p{color:red}</style><p>x"),
    ("<head><title>T</title><style>p{color:red}</style><meta name=x><style>b{color:blue}</style></head>B",
     "<style>p{color:red}</style><style>b{color:blue}</style>B"),
    ("<head><noscript><style>p{color:red}</style></noscript></head><p>x</p>", "<style>p{color:red}</style><p>x</p>"),
    ("<head><style>p{color:red}", "<style>p{color:red}</style>"),
    ("<head><template><style>p{color:red}</style></template></head><p>x</p>", "<p>x</p>"),
    ("<head><style>p{color:red;position:fixed}</style></head><blockquote>q</blockquote>",
     "<style>p{color:red}</style><blockquote>q</blockquote>"),
])
def test_a_heads_style_sheet_is_kept(html, written):
    """Python dropped a head's sheets with the head. A browser applies them as it applies one in the body, and Chromium
    one in a head's <noscript> too, with scripting off; one in a <template> applies to nothing."""
    assert sanitizer.sanitize(html) == (written, NOTHING_BLOCKED)
    assert_html_as_python_wrote_it(html, load_images=False)


def test_a_heads_style_sheet_is_held_to_the_css_checks():
    html = "<head><style>@import url(https://e.example.test/i.css); body{background:url(https://t.example.test/b.png)}</style></head>v"
    assert sanitizer.sanitize(html) == ("v", {**NOTHING_BLOCKED, "blocked_css_urls": 1})
    assert sanitizer.sanitize(html, load_images=True) == \
        ('<style>body{background:url("https://t.example.test/b.png")}</style>v', NOTHING_BLOCKED)
    assert_html_as_python_wrote_it(html, load_images=False)
    assert_html_as_python_wrote_it(html, load_images=True)


@pytest.mark.parametrize(("html", "written"), [
    ("<form>a<form>b</form>c</form>d", "cd"),
    ("<button>a<button>b</button>c</button>d", "cd"),
    ("<select>a<select>b</select>c</select>d", "bcd"),
    ("<select><input>after", "after"),
    ("<form><p>a<form>b</form>c</form>d", "cd"),
    ("<form><div>a<form>b</form>c</div></form>d", "d"),
    ("<form><h1>x<h2>y</h2>z<form>a</form>b</form>c", "bc"),
    ("<form><style></form>x</style>y</form>z", "z"),
    ("<form><template><form>x</form>y</template>z</form>w", "w"),
    ("<button><table><button>x</button>y</table>z</button>w", "w"),
    ("<button><table></button></table>after</button>x", "x"),
    ("<button><select></button>after", ""),
    ("<button><svg><button></button>x</svg>y</button>z", "z"),
    ("<button><svg><foreignObject></button>after</foreignObject></svg>x</button>y", "y"),
])
def test_a_form_button_or_select_ends_where_a_browser_ends_it(html, written):
    """Python skipped a form, button or select to the end tag that balanced its count, losing the text after one nested
    in it. A browser ends a form at the first </form> in it and a button or select at one of its own nested in it,
    nesting them only behind a <template>, a <table>, an <object> or the like, and Chromium shows the text of each as
    written here once its forms, buttons, selects, svgs and templates are taken out."""
    assert sanitizer.sanitize(html) == (written, NOTHING_BLOCKED)
    assert_html_as_python_wrote_it(html, load_images=False)


@pytest.mark.parametrize(("html", "written"), [
    ("<form>a<div>b<form>c</form>d</div>e</form>f", "f"),
    ("<form><table></form></table>after", "</table>after"),
    ("<form><select></form>y</select>z", "yz"),
])
def test_a_form_keeps_to_its_end_tag_where_a_browser_leaves_something_open(html, written):
    """Where a browser leaves something open in a form at its end tag, or forgets the form because the end tag doesn't
    reach it, where the rest ends turns on elements the sanitizer doesn't follow, the form's ancestors among them, so
    it keeps to the end tag as Python did. Chromium shows "ef", nothing, and nothing."""
    assert sanitizer.sanitize(html) == (written, NOTHING_BLOCKED)
    assert_html_as_python_wrote_it(html, load_images=False)


@pytest.mark.parametrize(("html", "written"), [
    ("<noscript><p>n</p></noscript>after", "<p>n</p>after"),
    ("<noscript><noscript>a</noscript>b</noscript>c", "abc"),
    ("<object data='x'><p>o</p></object>after", "<p>o</p>after"),
    ("<object data=' DATA:text/html,x'>fb</object>z", "fbz"),
    ("<object data=x><object type=image/png>inner</object>outer</object>z", "outerz"),
    ("<xml>abc", "abc"),
    ("<xml>a<xml>b</xml>c", "abc"),
    ("<xml>a<xml hidden>b</xml>c", "ac"),
    ("<svg><p>x</p></svg>after", "<p>x</p>after"),
    ("<math><div>x</div></math>after", "<div>x</div>after"),
    ("<svg><g><font color=red>x</font>after", '<font color="red">x</font>after'),
    ("<svg></p>x", "</p>x"),
    ("<svg><svg><p>x</p></svg>y</svg>z", "<p>x</p>yz"),
    ("<math><annotation-xml><svg><p>x</p></svg></annotation-xml></math>z", "<p>x</p>z"),
    ("<form><svg><b>x</b></svg></form>after", "after"),
    ("<button><svg></p></button>after", "after"),
])
def test_what_a_browser_shows_of_a_dropped_element_shows(html, written):
    """Python dropped a <noscript>, an <object> and an <xml> with all each held, and an <svg> or <math> to the end tag
    that balanced its count. In the frame, which runs no script and loads no object, a browser shows a noscript's
    content, an object's fallback, an unclosed xml's content as any element's, and the HTML it breaks out of an svg or
    math at, and Chromium shows the text of each as written here once its svgs, maths, forms and buttons are taken
    out."""
    assert sanitizer.sanitize(html) == (written, NOTHING_BLOCKED)
    assert_html_as_python_wrote_it(html, load_images=False)


@pytest.mark.parametrize(("html", "written"), [
    ("<noscript hidden><p>n</p></noscript>after", "after"),
    ("<noscript style='color:red'><p>n</p></noscript>after", "after"),
    ("<object type='IMAGE/GIF' data='https://e.example.test/x.gif'>fb</object>z", "z"),
    ("<object data=' ABOUT:blank'>fb</object>z", "z"),
    ("<object data='#x'>fb</object>z", "z"),
    ("<object data='ftp://e.example.test/x'>fb</object>z", "z"),
    ("<xml hidden>abc", ""),
    ("<xml>abc</xml>def", "def"),
    ("<xml>a<xml>b</xml>c</xml>d", "d"),
    ("<p>a</p><xml><blockquote>q</blockquote></xml>b", "<p>a</p>b"),
    ("<svg><font>x</font>after", ""),
    ("<svg><foreignObject><p>x</p></foreignObject></svg>after", "after"),
    ("<math><annotation-xml encoding=text/html><p>x</p></annotation-xml></math>z", "z"),
])
def test_what_may_hide_a_dropped_elements_content_keeps_it_dropped(html, written):
    """An attribute that may hide what an element holds, which it would lose unwrapped, keeps it dropped, as do an
    object that may be an image or a frame of its own, a closed xml (an Office document's settings, which show as stray
    words), and HTML in an svg's or math's integration point, which the core doesn't follow."""
    assert sanitizer.sanitize(html) == (written, NOTHING_BLOCKED)
    assert_html_as_python_wrote_it(html, load_images=False)


def test_a_closed_xml_takes_back_what_it_counted():
    held = ("<xml><img src='https://e.example.test/x.png'><a href=javascript:x>l</a>"
            "<p style='background:url(https://e.example.test/b.png)'>p</p>")
    assert sanitizer.sanitize(held + "</xml>after") == ("after", NOTHING_BLOCKED)
    assert sanitizer.sanitize(held + "after") == \
        ("<img/><a>l</a><p>p</p>after", {"blocked_images": 1, "blocked_links": 1, "blocked_css_urls": 1})
    for html in (held + "</xml>after", held + "after", "<p>a</p><xml><blockquote>q</blockquote>b"):
        assert_html_as_python_wrote_it(html, load_images=False)


def test_a_blocked_url_adds_to_what_the_caller_counted_as_python_did():
    """A remote url() counts once for each declaration it drops; a caller that never counted starts at nought."""
    css = "background:url(https://t.example.test/a.png),url(https://t.example.test/b.png)"
    for sheet in (sanitizer.sanitize_css_stylesheet, python_sanitize_css_stylesheet):
        ctx = SimpleNamespace(load_images=False)
        sheet(f"p{{{css}}}q{{{css};list-style:url(http://t.example.test/c.png)}}", ctx)
        assert ctx.blocked_css_urls == 3
    assert sanitizer.sanitize(f'<p style="{css}">x</p><style>p{{{css}}}</style>')[1] == \
        python_sanitize(f'<p style="{css}">x</p><style>p{{{css}}}</style>')[1] == \
        {**NOTHING_BLOCKED, "blocked_css_urls": 2}


def test_the_tokens_read_back_are_the_ones_a_browser_reads():
    assert mailmind_leaves.html_tokens('<P Title="a &amp; b">x<!--c--></p><br/><style>a<b</style>') == [
        ("start", "p", [("title", "a & b")]), ("text", "x", []), ("comment", "c", []), ("end", "p", []),
        ("start", "br", []), ("start", "style", []), ("text", "a<b", []), ("end", "style", []),
    ]


@pytest.mark.parametrize("html", [
    "<p title='caf\udce9'>caf\udce9</p>",
    "<a href='https://e.example.test/\udce9'>\ud83d\ude00</a>",
    "<p style='font-family:caf\udce9'>x</p><style>p{font-family:\udce9}</style>",
    "<img src='data:image/png;\udc80'>",
], ids=ascii)
@pytest.mark.parametrize("load_images", [False, True])
def test_a_lone_surrogate_reads_as_python_read_it(html, load_images):
    """An undecodable byte the email package carries as a lone surrogate reads as U+FFFD, one for one, which nothing
    the sanitizer asks of a character tells apart from it."""
    assert_html_as_python_wrote_it(html, load_images)


def test_an_escape_naming_a_surrogate_is_written_as_the_replacement_character():
    """Python wrote the lone surrogate itself, which the page could never have been sent."""
    assert python_sanitize_inline_style("font-family:\\D800", Ctx(False)) == "font-family:\ud800"
    assert sanitizer.sanitize_inline_style("font-family:\\D800", Ctx(False)) == "font-family:\ufffd"


# CSS that Python wrote so that a browser read it otherwise than Python checked it: up to where a later value's string
# ended, and the rest of that string as CSS. In Chromium each made an element position:fixed.
READ_OTHERWISE = [
    # An escape decodes to a comment opener; a later value's string closes it.
    'font-family:\\/\\*;font-family:"\\*\\/;position:fixed;top:0;left:0;width:100px;"',
    'p{font-family:\\/\\*}q{font-family:"\\*\\/}*{position:fixed;top:0}"}',
    # Taking a comment out joins a slash and a star.
    'font-family:a//**/*;font-family:"*/;position:fixed;top:0;x:"',
    'background:ur//**/*;font-family:"*/l(https://t.example.test/x);x:"',
    'p{font-family:a//**/*}q{font-family:"*/}*{position:fixed;top:0}"}',
    # An at-rule's condition may hold one.
    '@media /*{p{font-family:"*/{*{position:fixed}}"}}',
    # A line break ends a selector's string there.
    'a[title="x\n"]{color:red}q{font-family:"]{}*{position:fixed}"}',
    # A value opens a square bracket and a selector closes it, so the next selector is read as declarations.
    'p{font-family:[}a]{color:red}x;position:fixed;top:0;y{color:blue}',
    'p{color:red}a[{color:red}b]{color:red}x;position:fixed;top:0;y{color:blue}',
]


@pytest.mark.parametrize("css", READ_OTHERWISE)
def test_css_a_browser_would_read_otherwise_is_written_as_the_oracle_writes_it(css):
    assert_css_as_python_wrote_it(css, load_images=False)


@pytest.mark.parametrize("css", READ_OTHERWISE)
def test_no_written_css_opens_a_comment(css):
    """Nor reads otherwise: what is written in its place is read as it was written, `position:fixed` inside a string."""
    for entry in (sanitizer.sanitize_inline_style, sanitizer.sanitize_css_stylesheet):
        written = entry(css, Ctx(False))
        assert_reads_as_written(written)
        assert "position" not in re.sub(r"\"[^\"]*\"|'[^']*'", "", written), written
