"""A webmail install's people kept apart, against the served program in people mode (served.served_people) and the fake
provider it signs people in through (fakes/oidc_server.py): what anyone not signed in reaches (nothing but the
sign-in), a session's CSRF token good in that session alone, and each person's data and events their own.

test_http_people_sessions.py says when a session ends; test_http_sign_in.py how one begins.
"""
import http.client
import json
from urllib.parse import unquote, urlsplit

import pytest

import conftest
import problems
import route_tables
import served
from app_client import AppClient
from event_stream import Stream

ADA = "ada@example.test"
BOB = "bob@example.test"
LOGIN = "/auth/login"
SIGN_IN = "/problems/sign-in"
# What needs no session: the health check, on loopback alone (test_http_healthz.py).
HEALTH = ("GET", "/healthz")


@pytest.fixture
def webmail(tiny_build, tmp_path_factory):
    with served.served_people(tiny_build, tmp_path_factory, conftest.NOW, conftest._home) as server:
        yield server


def another(webmail, email):
    """A browser of its own on the same install, `email` signed in on it."""
    browser = AppClient(webmail.port)
    back = browser.sign_in(webmail.provider, email)
    assert back.status == 303, back
    return browser


def asked(webmail, method, path, headers=None):
    """A request as the page's would be, with no cookie: (status, its headers, its body). The body of an event stream,
    which goes on until the server stops, is left unread."""
    sent = {"Host": f"127.0.0.1:{webmail.port}", "Sec-Fetch-Site": "same-origin", **(headers or {})}
    body = None
    if method == "POST":
        sent.update({"Origin": webmail.origin, "Content-Type": "application/json", "X-CSRF-Token": "x" * 43})
        body = b"{}"
    conn = http.client.HTTPConnection("127.0.0.1", webmail.port, timeout=60)
    try:
        conn.request(method, path, body=body, headers=sent)
        r = conn.getresponse()
        kind = r.getheader("content-type") or ""
        return r.status, {k.lower(): v for k, v in r.getheaders()}, b"" if kind.startswith("text/event-stream") else r.read()
    finally:
        conn.close()


def signed_out_rightly(method, path, status, headers, body):
    """Whether a request with no session got what it should: the sign-in problem from the API (the event stream
    included) and from any change, and a page's browser sent to sign in, to come back to that page."""
    if path.startswith("/api/") or method != "GET":
        if status != 401 or headers.get("content-type") != problems.CONTENT_TYPE:
            return False
        said = json.loads(body)
        return said.get("type") == SIGN_IN and said.get("login") == LOGIN
    location = headers.get("location", "")
    if path == "/":
        return status == 302 and location == LOGIN
    there = urlsplit(location)
    return status == 302 and there.path == LOGIN and unquote(there.query) == f"next={path}"


def test_nobody_signed_in_reaches_any_route(webmail):
    walk = sorted(route_tables.paths())
    assert ("GET", "/api/events") in walk and ("GET", "/m/1") in walk and ("POST", "/api/send") in walk
    wrong = []
    for method, path in walk:
        status, headers, body = asked(webmail, method, path)
        if (method, path) == HEALTH:
            if status != 200 or json.loads(body)["sessions"] != 0:
                wrong.append((method, path, status, headers.get("location"), body[:80]))
            continue
        if not signed_out_rightly(method, path, status, headers, body):
            wrong.append((method, path, status, headers.get("location"), body[:80]))
    assert wrong == []
    assert not (webmail.home / "people").exists() or list((webmail.home / "people").iterdir()) == []


def test_the_fronts_own_routes_need_no_session_but_sign_out_does(webmail):
    front = {(method, path) for method, path, _ in route_tables.front_routes()}
    admin = {("GET", "/api/admin/people"), ("POST", "/api/admin/people/limit"), ("POST", "/api/admin/ai-key"),
             ("POST", "/api/admin/ai-key/clear"), ("POST", "/api/admin/retention")}
    assert front == {("GET", "/auth/login"), ("GET", "/auth/callback"), ("POST", "/auth/logout")} | admin
    for method, path in sorted(admin):      # the admin routes are a signed-in admin's (test_http_admin.py)
        status, headers, body = asked(webmail, method, path)
        assert signed_out_rightly(method, path, status, headers, body), (method, path, status)
    status, headers, _ = asked(webmail, "GET", "/auth/login", {"Sec-Fetch-Site": "none", "Sec-Fetch-Mode": "navigate"})
    assert status == 302 and headers["location"].startswith(webmail.provider.issuer + "/login?")
    status, _, _ = asked(webmail, "GET", "/auth/callback?state=forged&code=forged",
                         {"Sec-Fetch-Site": "same-site", "Sec-Fetch-Mode": "navigate", "Sec-Fetch-Dest": "document"})
    assert status == 400
    status, headers, body = asked(webmail, "POST", "/auth/logout")
    assert signed_out_rightly("POST", "/auth/logout", status, headers, body)


def test_a_sessions_token_is_good_in_that_session_alone(webmail):
    webmail.sign_in(ADA)
    ada_token = webmail.csrf
    bob = another(webmail, BOB)
    assert bob.csrf != ada_token
    # ada's token, in bob's session: refused on a route and on the sign-out, and bob stays signed in.
    stolen = {"X-CSRF-Token": ada_token}
    assert bob.post("/api/preferences", {"draft_ahead": True}, headers=stolen).status == 403
    assert bob.post("/auth/logout", headers=stolen).status == 403
    assert bob.get("/api/accounts").status == 200
    assert bob.get("/api/preferences").json["preferences"]["draft_ahead"] is False
    # And bob's in ada's.
    assert webmail.post("/auth/logout", headers={"X-CSRF-Token": bob.csrf}).status == 403
    assert webmail.get("/api/accounts").status == 200
    # Each with their own, it goes.
    assert bob.post("/api/preferences", {"draft_ahead": True}).status == 200
    assert webmail.sign_out().status == 303


def test_a_preference_one_person_sets_is_theirs_alone(webmail):
    webmail.sign_in(ADA)
    bob = another(webmail, BOB)
    assert webmail.post("/api/preferences", {"draft_ahead": True}).status == 200
    assert webmail.get("/api/preferences").json["preferences"]["draft_ahead"] is True
    assert bob.get("/api/preferences").json["preferences"]["draft_ahead"] is False
    # Each signed in with their own mailbox, and no other's.
    assert [a["email"] for a in webmail.get("/api/accounts").json["accounts"]] == [ADA]
    assert [a["email"] for a in bob.get("/api/accounts").json["accounts"]] == [BOB]


def draft_dropped(browser, email):
    """A draft saved on `browser`'s person's own mailbox and dropped again, which every tab of theirs hears of (the
    outbox panel's `outbox` event), and nothing reaches a mail server for."""
    saved = browser.post("/api/draft", {"account": email, "mode": "new", "to": ["lin@example.test"], "subject": "Hello",
                                        "text": "A draft.", "autosave": True})
    assert saved.status == 200, saved
    dropped = browser.post("/api/draft", {"account": email, "mode": "new", "draft_id": saved.json["draft_id"],
                                          "delete": True})
    assert dropped.status == 200, dropped


def run_of(frame):
    """The run an event's id names, `<run>-<n>`: each App's hub draws its own as it opens, and its stream's opening
    names it."""
    return frame.split("id: ")[1].split("\n")[0].rpartition("-")[0]


def test_one_persons_events_never_reach_anothers_stream(webmail):
    webmail.sign_in(ADA)
    bob = another(webmail, BOB)
    ada_hears, bob_hears = Stream(webmail), Stream(bob)
    try:
        assert ada_hears.status == bob_hears.status == 200
        ada_run, bob_run = run_of(ada_hears.frame()), run_of(bob_hears.frame())
        assert ada_run != bob_run, "each App has a hub of its own"
        # Something happens in ada's App, and her tab hears of it.
        draft_dropped(webmail, ADA)
        heard = ada_hears.event()
        assert "event: outbox" in heard and run_of(heard) == ada_run
        # Then in bob's: the first thing his tab hears is his own, and nothing of ada's came before it.
        draft_dropped(bob, BOB)
        heard = bob_hears.event()
        assert "event: outbox" in heard and run_of(heard) == bob_run
    finally:
        ada_hears.close()
        bob_hears.close()
