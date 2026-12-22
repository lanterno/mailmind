"""The routes the server registers are the paths api/openapi.json names, each way.

The document is kept by hand, so a route added to the server and never written down would be one the page's types and the
Mac app's don't know, and a path left in the document after its route went would be one they still offer. A route is a
`.route("<literal path>", <method>(<handler>))` in core/crates/mm-server/src/routes/, as AGENTS.md says of one, so this
reads them there; the served suites then ask each (tests/api/test_http_perimeter_matrix.py)."""
import pathlib
import re

import schema_document

ROUTES = pathlib.Path(schema_document.ROOT) / "core" / "crates" / "mm-server" / "src" / "routes"
METHOD = r"(?:get|post|put|patch|delete|head)"
ROUTE = re.compile(r'\.route\(\s*(?:"([^"]*)"|(\w+))\s*,\s*((?:axum::routing::)?' + METHOD + r'\([\w:]+\)(?:\s*\.' + METHOD
                   + r'\([\w:]+\))*)\s*\)')
# page.rs registers each of its places in a loop over this list.
PLACES = re.compile(r'const PLACES: \[&str; \d+\] = \[(.*?)\];', re.S)


def registered():
    """Every route in the source, as (METHOD, path), a `{*rest}` written as the document writes it, `{rest}`."""
    found = set()
    for file in sorted(ROUTES.glob("*.rs")):
        text = file.read_text(encoding="utf-8")
        routes = list(ROUTE.finditer(text))
        assert len(routes) == text.count(".route("), f"{file.name} registers a route in a form this check doesn't read"
        for route in routes:
            literal, name, methods = route.groups()
            if literal is None:
                listed = PLACES.search(text)
                assert name == "place" and listed, f"{file.name} registers {name}, which this check doesn't know"
                paths = re.findall(r'"([^"]*)"', listed.group(1))
            else:
                paths = [literal]
            for path in paths:
                for method in re.findall(METHOD + r"(?=\()", methods):
                    found.add((method.upper(), path.replace("{*", "{")))
    return found


def documented():
    return {(method, path) for method, path, _ in schema_document.operations()}


def test_every_route_of_the_api_is_in_the_document_and_every_path_of_it_is_served():
    served = {route for route in registered() if route[1].startswith("/api/")}
    named = {route for route in documented() if route[1].startswith("/api/")}
    assert served - named == set(), "routes api/openapi.json doesn't name"
    assert named - served == set(), "paths of api/openapi.json no route serves"
    assert len(served) > 100       # the check reads the routes it holds


def test_every_place_of_the_page_in_the_document_is_served_and_the_rest_are_its_spellings():
    """The page's own places: the document names each once, and the server also answers one written with a closing slash."""
    served = {route for route in registered() if not route[1].startswith("/api/")}
    named = {route for route in documented() if not route[1].startswith("/api/")}
    assert named - served == set(), "places of api/openapi.json no route serves"
    spelled = {(method, path) for method, path in served - named
               if path.endswith("/") and any(known == (method, path + "{" + known[1].rsplit("{", 1)[-1])
                                             for known in named if "{" in known[1])}
    assert served - named - spelled == set(), "places api/openapi.json doesn't name"


# ── the paths the tests ask ────────────────────────────────────────────────────────────────────────────

TESTS = pathlib.Path(schema_document.ROOT) / "tests"
# A path of the API as a test writes it, up to a query or to a value put in it, and not a test file's own
# (`tests/api/`). A pattern's `\.` is a dot.
WRITTEN = re.compile(r"(?<!tests)/api/[\w./-]*")
# The paths no route takes that a test asks on purpose, or names that are no path of MailMind's.
NO_ROUTE = {
    "/api/no-such-route", "/api/accounts/no-such-action",
    # What isn't quite the frame's document (test_http_mail_frame.py), and what isn't quite the API (the perimeter's).
    "/api/message/abc/body.html", "/api/message/1/2/body.html", "/api/message//body.html", "/api/message/body.htm",
    "/api/message/99999999999999999999/body.html", "/api/message/body.html/", "/api/message/BODY.HTML",
    "/api/message/1/body/../../../", "/api/../api/", "/api//",
    # Two tests' ids, each of a path and a field (test_http_keychain.py).
    "/api/ai/key-key", "/api/accounts/bridge-password-password",
    # Stalwart's sign-in, and its script's.
    "/api/auth", "/api/auth/client",
}


def written():
    """Every path of the API the tests write, as {path: the files that write it}."""
    found = {}
    for file in sorted(TESTS.rglob("*.py")):
        if file != pathlib.Path(__file__).resolve():
            for path in WRITTEN.findall(file.read_text(encoding="utf-8").replace("\\.", ".")):
                found.setdefault(path.rstrip("."), set()).add(str(file.relative_to(TESTS)))
    return found


def test_every_path_of_the_api_a_test_writes_is_one_there_is():
    """A route renamed or gone leaves no test asking it: a test that looks for a refusal would go on passing, and the
    suites only CI runs (Stalwart's, the install's) would say nothing here. A path cut short, by a value put in it or to
    stand for many, is held to be the beginning of one."""
    # The install's admin routes, the front's own, which the document leaves out.
    admin = set(re.findall(r"/api/admin/[\w/-]+", (ROUTES / "admin.rs").read_text(encoding="utf-8")))
    known = {path for _, path in documented()} | admin
    asked = written()
    strangers = {path: sorted(files) for path, files in asked.items() if path not in known | NO_ROUTE
                 and not (path.endswith("/") and any(each.startswith(path) for each in known))}
    assert strangers == {}
    assert NO_ROUTE <= set(asked), "an exception no test needs"
    assert len(set(asked) & known) > 100       # the check reads the paths it holds
