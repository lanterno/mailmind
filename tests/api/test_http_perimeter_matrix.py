"""The perimeter matrix: every route the app has, and what no route matches, against each way a request can be wrong, on the
server as a program. The walk reads the route table (support/route_tables.py), so a route added
tomorrow is in it. core/crates/mm-server/tests/perimeter.rs pins each check on its own, and
test_http_post_guards.py a few routes end to end.

The routes are the server's own, so a refusal is told from a route's answer by what it says: the perimeter's 403 with its own
words, as a problem document of no type of the app's. An honest request reaching each route shows those words are the
perimeter's, and none of the refused ones changes anything: on the mail server, or in people mode in what ada's App
keeps (`Kept`).

A server with a public name (MAILMIND_PUBLIC_NAME, `named_app`) is walked as well: by that name every route answers 401
until sign-in exists, with HSTS; a wrong name, or a right one with the wrong Origin, is refused on every route; and
loopback still reaches its route.

Each walk runs twice: on the server as one person's (`app`), and as a webmail install's in people mode with ada signed
in (served.served_people), where the front hands each request to her App with her session's CSRF token. There the
public name is walked too: a wrong one is refused on every route, and the right one reaches each route, with HSTS.

The health check (`HEALTH`) is the one route a public name never reaches, in either: it answers on loopback alone, with
no session, so by the public name it is refused in its own words, and the walks by that name leave it to its own row.
test_http_people.py walks the routes with no one signed in.
"""
import hashlib
import http.client
import json

import pytest

import conftest
import problems
import route_tables
import served
from fixtures import tiny_build

BAD_HOST = "bad host/origin"
CROSS_SITE = "cross-site request"
NOT_THE_PAGE = "same-origin request required"
NO_ORIGIN = "origin required"
BAD_TOKEN = "bad or missing CSRF token"
PERIMETER = {BAD_HOST, CROSS_SITE, NOT_THE_PAGE, NO_ORIGIN, BAD_TOKEN}

# A route the walk names by a value that is there, so the route's own "not found" can't be taken for no route at all.
THERE = {"/assets/1": "/" + tiny_build.SCRIPT}
# The route that answers on loopback alone, and what it says by the public name.
HEALTH = ("GET", "/healthz")
LOOPBACK_ALONE = "the health check answers on this machine alone"


def image(site):
    return {"Sec-Fetch-Site": site, "Sec-Fetch-Mode": "no-cors", "Sec-Fetch-Dest": "image"}


def wrong_for_any_request(port):
    """What is wrong whatever the method: (what it is, its headers, the refusal)."""
    return [("a rebound name", {"Host": "rebound.example.test"}, BAD_HOST),
            ("a rebound name on this port", {"Host": f"rebound.example.test:{port}"}, BAD_HOST),
            ("this machine on another port", {"Host": f"127.0.0.1:{port + 1}"}, BAD_HOST),
            ("this name with no port", {"Host": "127.0.0.1"}, BAD_HOST),
            ("another site's Origin", {"Origin": "http://evil.example.test"}, BAD_HOST),
            ("this name by another scheme", {"Origin": f"https://127.0.0.1:{port}"}, BAD_HOST),
            ("no origin to speak of", {"Origin": "null"}, BAD_HOST),
            ("another site's image", image("cross-site"), CROSS_SITE),
            ("another port's image", image("same-site"), CROSS_SITE)]


def wrong_for_a_post():
    return [("a request that says nothing of where it came from", {"Sec-Fetch-Site": None}, NOT_THE_PAGE),
            ("a typed URL", {"Sec-Fetch-Site": "none"}, NOT_THE_PAGE),
            ("no Origin", {"Origin": None}, NO_ORIGIN),
            ("no token", {"X-CSRF-Token": None}, BAD_TOKEN),
            ("an empty token", {"X-CSRF-Token": ""}, BAD_TOKEN),
            ("a wrong token", {"X-CSRF-Token": "not-the-token"}, BAD_TOKEN)]


def wrong_for_an_api_read():
    return [("a request that says nothing of where it came from", {"Sec-Fetch-Site": None}, NOT_THE_PAGE),
            ("a typed URL", {"Sec-Fetch-Site": "none"}, NOT_THE_PAGE)]


def routes(method=None):
    """Every route, as (method, a path it answers)."""
    return sorted((m, THERE.get(p, p)) for m, p in route_tables.paths() if method in (None, m))


class Answer:
    def __init__(self, status, content_type, body, headers=None):
        self.status, self.content_type, self.body = status, content_type, body
        self.headers = {name.lower(): value for name, value in (headers or [])}

    def problem(self):
        """The problem document it is, or None."""
        if self.content_type != problems.CONTENT_TYPE:
            return None
        try:
            return json.loads(self.body)
        except ValueError:
            return None

    def refused_by_the_perimeter(self):
        doc = self.problem()
        return self.status == 403 and doc is not None and doc.get("type") == "about:blank" and doc.get("detail") in PERIMETER

    def no_route(self):
        """What a server answers where no route matches: a 404 of no type of the app's, or the line of text saying so."""
        doc = self.problem()
        return self.status == 404 and (self.body == b"not found" if doc is None else doc == problems.blank(404, "not found"))

    def from_a_route(self):
        """An answer only a route gives: JSON, or a problem of one of the app's own types."""
        doc = self.problem()
        return self.content_type.startswith("application/json") or (doc is not None and doc.get("type") != "about:blank")

    def __repr__(self):
        return f"{self.status} {self.content_type} {self.body[:80]!r}"


def knock(app, method, path, headers):
    """A request as the page's would be, with `headers` over it (None takes one away), and what it answered: with the
    cookies `app` keeps, a webmail person's session among them. The body of an event stream, which goes on until the
    server stops, is left unread."""
    sent = {"Host": f"127.0.0.1:{app.port}", "Sec-Fetch-Site": "same-origin", "X-CSRF-Token": app.csrf,
            "Cookie": app.cookie_header()}
    body = None
    if method == "POST":
        sent.update({"Origin": app.origin, "Content-Type": "application/json"})
        body = b"{}"
    sent = {name: value for name, value in sent.items() if value is not None}
    for name, value in headers.items():
        if value is None:
            sent.pop(name, None)
        else:
            sent[name] = value
    conn = http.client.HTTPConnection("127.0.0.1", app.port, timeout=60)
    try:
        conn.request(method, path, body=body, headers=sent)
        r = conn.getresponse()
        content_type = r.getheader("content-type") or ""
        answered = b"" if content_type.startswith("text/event-stream") else r.read()
        return Answer(r.status, content_type, answered, r.getheaders())
    finally:
        conn.close()


def refusals(app, walk, cases):
    """What didn't answer as it should: each route, in each way it can be wrong."""
    wrong = []
    for method, path in walk:
        for what, headers, error in cases:
            r = knock(app, method, path, headers)
            if (r.status, r.problem(), r.content_type) != (403, problems.blank(403, error), problems.CONTENT_TYPE):
                wrong.append((method, path, what, r))
    return wrong


ADA = "ada@example.test"


class Kept:
    """What a webmail install keeps of its people, each file under `people/` by its bytes: there a refused request
    reaches no mail server (no App runs workers, and none is pointed at the world's), so what would show it got through
    is ada's App writing her database, her settings or her sealed items. `writes` is each file changed since `mark`."""

    def __init__(self, home):
        self.root = home / "people"

    def mark(self):
        return {str(p.relative_to(self.root)): hashlib.sha256(p.read_bytes()).hexdigest()
                for p in sorted(self.root.rglob("*")) if p.is_file()}

    def writes(self, since):
        now = self.mark()
        return sorted(name for name in since.keys() | now.keys() if since.get(name) != now.get(name))


@pytest.fixture(params=["one person", "people"])
def walked(request, tiny_build, tmp_path_factory):
    """The server the walks below are made on: as one person's (`app`), and as a webmail install's with ada signed in.
    Its `watched` tells what a walk changed: the world's mail servers for the one, ada's stored App for the other."""
    if request.param == "one person":
        world = request.getfixturevalue("world")
        with served.serving(request, world, tiny_build, tmp_path_factory, conftest.NOW, conftest._home) as server:
            server.watched = world
            yield server
        return
    with served.served_people(tiny_build, tmp_path_factory, conftest.NOW, conftest._home) as server:
        assert server.sign_in(ADA).status == 303
        server.watched = Kept(server.home)
        assert server.watched.mark(), "ada's App keeps something to watch"
        yield server


def test_an_honest_request_reaches_every_route(walked):
    """So that a refusal below is the perimeter refusing, and not this walk missing the door."""
    walk = routes()
    assert {("GET", "/"), ("GET", "/api/events"), ("POST", "/api/send"), ("POST", "/api/cleanup/execute"),
            ("POST", "/api/ai/do-confirm")} <= set(walk)
    missed = [(method, path, r) for method, path in walk
              if (r := knock(walked, method, path, {})).refused_by_the_perimeter() or r.no_route() or r.status >= 500]
    assert missed == []


def test_every_read_is_refused_from_anywhere_else(walked):
    since = walked.watched.mark()
    assert refusals(walked, routes("GET"), wrong_for_any_request(walked.port)) == []
    assert walked.watched.writes(since) == []


def test_every_read_of_the_api_is_refused_unless_the_page_asked(walked):
    api = [r for r in routes("GET") if r[1].startswith("/api/")]
    assert refusals(walked, api, wrong_for_an_api_read()) == []


def test_every_post_is_refused_from_anywhere_else(walked):
    since = walked.watched.mark()
    assert refusals(walked, routes("POST"), wrong_for_any_request(walked.port)) == []
    assert walked.watched.writes(since) == []


def test_every_post_is_refused_without_its_origin_and_its_token(walked):
    since = walked.watched.mark()
    assert refusals(walked, routes("POST"), wrong_for_a_post()) == []
    assert walked.watched.writes(since) == []


def test_another_sites_link_opens_the_page_and_nothing_else(walked):
    """A top-level visit to `/` is the one thing another site may start."""
    def from_a_site(dest):
        return {"Sec-Fetch-Site": "cross-site", "Sec-Fetch-Mode": "navigate", "Sec-Fetch-Dest": dest}
    page = knock(walked, "GET", "/", from_a_site("document"))
    assert (page.status, page.content_type.split(";")[0]) == (200, "text/html")
    others = [r for r in routes("GET") if r[1] != "/"]
    assert refusals(walked, others, [("another site's link", from_a_site("document"), CROSS_SITE)]) == []
    assert refusals(walked, routes("GET"), [(f"another site's {dest}", from_a_site(dest), CROSS_SITE)
                                         for dest in ("iframe", "embed", "script")]) == []


def test_no_other_method_reaches_a_route(walked):
    """Not even with every header right, on a server that would take the method further."""
    since = walked.watched.mark()
    let_through = {(method, path): r for method in ("HEAD", "PUT", "DELETE", "PATCH", "OPTIONS", "TRACE")
                   for _, path in routes() if (r := knock(walked, method, path, {"Origin": walked.origin})).status < 400}
    assert let_through == {}
    assert walked.watched.writes(since) == []


ODD_PATHS = ("/%61pi/{0}", "/api%2F{0}", "//api/{0}", "///api/{0}", "/./api/{0}", "/api/../api/{0}", "/x/../api/{0}",
             "/api//{0}", "/API/{0}", "/api/{0}/", "/api/{0}%00", "/api/{0};x", "/\\api/{0}",
             "http://127.0.0.1/api/{0}", "/api/message/1/body/../../../{0}", "/%2e/api/{0}", "/next/../api/{0}",
             "/m/../api/{0}", "/brief/../api/{0}", "/assets/../api/{0}")

# A route each method's walk writes oddly, one an honest request with nothing in its body has answer with JSON, so a route that
# ran would show.
ODDLY = {"GET": "accounts", "POST": "preferences"}


def test_a_path_written_oddly_gets_no_further_from_a_typed_url(walked):
    """The perimeter judges a path as it reads it: what it doesn't take for the API must not then run as the API."""
    for method, word in ODDLY.items():
        assert knock(walked, method, f"/api/{word}", {}).from_a_route()
    since = walked.watched.mark()
    ran = [(method, path, r) for method, word in ODDLY.items() for path in (p.format(word) for p in ODD_PATHS)
           if (r := knock(walked, method, path, {"Sec-Fetch-Site": None, "X-CSRF-Token": None, "Origin": None})).from_a_route()
           or r.status >= 500]
    assert ran == []
    assert walked.watched.writes(since) == []


def test_what_no_route_matches_is_refused_just_the_same(walked):
    """What's wrong with a request is wrong before anyone asks whether a route takes it."""
    assert refusals(walked, [("GET", "/api/no-such-route"), ("GET", "/no-such-page")], wrong_for_any_request(walked.port)) == []
    assert refusals(walked, [("GET", "/api/no-such-route")], wrong_for_an_api_read()) == []
    assert refusals(walked, [(method, "/api/no-such-route") for method in ("POST", "PUT", "DELETE")],
                    [*wrong_for_any_request(walked.port), *wrong_for_a_post()]) == []
    assert knock(walked, "GET", "/api/no-such-route", {}).no_route()
    assert knock(walked, "POST", "/api/no-such-route", {}).no_route()
    assert knock(walked, "GET", "/no-such-page", {}).no_route()
    put = knock(walked, "PUT", "/api/no-such-route", {"Origin": walked.origin})
    assert (put.status, put.problem()) == (501, problems.blank(501, "not implemented"))


PUBLIC = "webmail.example.test"
PUBLIC_ORIGIN = f"https://{PUBLIC}"
HSTS = "max-age=31536000"
SIGN_IN_FIRST = problems.blank(401, "sign in first")


@pytest.fixture
def named_app(request, world, tiny_build, tmp_path_factory):
    """The server as `app` is, but served by PUBLIC over https too, as a proxy on this machine would reach it."""
    with served.serving(request, world, tiny_build, tmp_path_factory, conftest.NOW, conftest._home,
                        {"MAILMIND_PUBLIC_NAME": PUBLIC}) as server:
        yield server


def by_the_public_name():
    """What the page served by the public name sends: its Host, and its https Origin."""
    return {"Host": PUBLIC, "Origin": PUBLIC_ORIGIN}


def wrong_names(port):
    """A wrong name, or the right one with the wrong Origin: (what it is, its headers, the refusal)."""
    return [("the name by http", {"Host": PUBLIC, "Origin": f"http://{PUBLIC}"}, BAD_HOST),
            ("the name on the server's port", {"Host": f"{PUBLIC}:{port}", "Origin": f"{PUBLIC_ORIGIN}:{port}"}, BAD_HOST),
            ("the name with a trailing dot", {"Host": f"{PUBLIC}.", "Origin": PUBLIC_ORIGIN}, BAD_HOST),
            ("a sibling name", {"Host": "other.example.test", "Origin": "https://other.example.test"}, BAD_HOST),
            ("a name below it", {"Host": f"mail.{PUBLIC}", "Origin": f"https://mail.{PUBLIC}"}, BAD_HOST),
            ("a rebound name", {"Host": "rebound.example.test", "Origin": PUBLIC_ORIGIN}, BAD_HOST),
            ("another site's Origin", {"Host": PUBLIC, "Origin": "https://evil.example.test"}, BAD_HOST),
            ("the name with loopback's Origin", {"Host": PUBLIC, "Origin": f"http://127.0.0.1:{port}"}, BAD_HOST),
            ("loopback with the name's Origin", {"Origin": PUBLIC_ORIGIN}, BAD_HOST)]


def test_by_a_public_name_a_wrong_name_is_refused_on_every_route(named_app, world):
    since = world.mark()
    walk = [*routes(), ("GET", "/api/no-such-route"), ("POST", "/api/no-such-route")]
    assert refusals(named_app, walk, wrong_names(named_app.port)) == []
    assert world.writes(since) == []


def test_without_a_public_name_that_name_is_refused_on_every_route(app, world):
    since = world.mark()
    assert refusals(app, routes(), [("a name it hasn't", by_the_public_name(), BAD_HOST)]) == []
    assert world.writes(since) == []


def test_an_honest_request_by_the_public_name_gets_401_with_hsts_until_sign_in_exists(named_app, world):
    """Nothing signs anyone in yet (#98), so by the public name every route fails closed."""
    since = world.mark()
    wrong = [(method, path, r) for method, path in [*routes(), ("GET", "/no-such-page")] if (method, path) != HEALTH
             if (r := knock(named_app, method, path, by_the_public_name())).problem() != SIGN_IN_FIRST
             or r.status != 401 or r.headers.get("strict-transport-security") != HSTS]
    assert wrong == []
    page = knock(named_app, "GET", "/", by_the_public_name())
    assert page.headers.get("cache-control") == "no-store"
    refused = knock(named_app, "GET", "/api/accounts", {"Host": "rebound.example.test"})
    assert refused.status == 403 and "strict-transport-security" not in refused.headers
    assert world.writes(since) == []


def test_with_a_public_name_loopback_still_reaches_its_route(named_app):
    missed = [(method, path, r) for method, path in routes()
              if (r := knock(named_app, method, path, {})).refused_by_the_perimeter() or r.no_route() or r.status == 401
              or r.status >= 500 or "strict-transport-security" in r.headers]
    assert missed == []
    assert knock(named_app, "GET", f"/api/{ODDLY['GET']}", {}).from_a_route()
    assert knock(named_app, "POST", f"/api/{ODDLY['POST']}", {}).from_a_route()


@pytest.fixture
def webmail(tiny_build, tmp_path_factory):
    """A webmail install, served by PUBLIC as every install is, with ada signed in."""
    with served.served_people(tiny_build, tmp_path_factory, conftest.NOW, conftest._home) as server:
        assert server.sign_in(ADA).status == 303
        yield server


def test_in_people_mode_a_wrong_name_is_refused_on_every_route(webmail):
    walk = [*routes(), ("GET", "/api/no-such-route"), ("POST", "/api/no-such-route")]
    assert refusals(webmail, walk, wrong_names(webmail.port)) == []


def test_in_people_mode_the_public_name_reaches_every_route_with_hsts(webmail):
    missed = [(method, path, r) for method, path in routes() if (method, path) != HEALTH
              if (r := knock(webmail, method, path, by_the_public_name())).refused_by_the_perimeter() or r.no_route()
              or r.status == 401 or r.headers.get("location", "").startswith("/auth/") or r.status >= 500 or r.headers.get("strict-transport-security") != HSTS]
    assert missed == []
    assert knock(webmail, "GET", f"/api/{ODDLY['GET']}", by_the_public_name()).from_a_route()
    assert knock(webmail, "POST", f"/api/{ODDLY['POST']}", by_the_public_name()).from_a_route()


@pytest.mark.parametrize("serving", ["named_app", "webmail"])
def test_the_health_check_answers_by_a_loopback_name_alone(request, serving):
    """By the public name it is refused, with HSTS, whoever asks; by loopback it answers, a session or none."""
    server = request.getfixturevalue(serving)
    refused = knock(server, *HEALTH, by_the_public_name())
    assert (refused.status, refused.problem()) == (403, problems.blank(403, LOOPBACK_ALONE))
    assert refused.headers.get("strict-transport-security") == HSTS
    for headers in ({}, {"Cookie": None, "X-CSRF-Token": None}, {"Host": f"localhost:{server.port}"}):
        answered = knock(server, *HEALTH, headers)
        assert answered.status == 200 and answered.headers.get("cache-control") == "no-store", headers
