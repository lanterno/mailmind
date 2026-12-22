"""What every POST must get past before a route runs: the body-size cap, the rebind check, the
CSRF token and this server's Origin. Malformed input gets a clean refusal. The golden files are in
tests/golden/http_post_guards/.
"""
import http.client
import json

import pytest

import problems
from contract import named
from fixtures import world as w

# The routes that send mail or act on queued sends, where a POST the page didn't make costs most.
SENDS = ("/api/send", "/api/draft", "/api/invite/rsvp", "/api/outbox/retry", "/api/outbox/cancel",
          "/api/outbox/sendnow", "/api/cleanup/execute")


def raw_post(app, path, body=b"{}", headers=()):
    """A POST whose headers the test writes itself, Content-Length included."""
    h = {"Host": f"127.0.0.1:{app.port}", "Origin": app.origin, "X-CSRF-Token": app.csrf,
         "Sec-Fetch-Site": "same-origin", "Content-Type": "application/json", "Content-Length": str(len(body)),
         **dict(headers)}
    conn = http.client.HTTPConnection("127.0.0.1", app.port, timeout=30)
    try:
        conn.putrequest("POST", path, skip_host=True, skip_accept_encoding=True)
        for k, v in h.items():
            conn.putheader(k, v)
        conn.endheaders()
        conn.send(body)
        r = conn.getresponse()
        return r.status, r.read().decode()
    finally:
        conn.close()


def about(copy, command, **fields):
    """A command's body, for a test that writes a request's headers itself."""
    return {"command": command, **fields, "rows": [named(copy)]}


def test_the_guards(app, golden, world):
    lunch = "ada-inbox-02-lunch-confirm.eml"
    seen = about(world.copy(lunch), "flag", flag="seen", on=True)
    for how, headers in (("without the CSRF token", {"X-CSRF-Token": None}),
                         ("with a wrong CSRF token", {"X-CSRF-Token": "nope"}),
                         ("from a rebinding host", {"Host": "evil.example.test"}),
                         ("with a foreign Origin", {"Origin": "http://evil.example.test"}),
                         ("without an Origin", {"Origin": None})):
        golden.record(f"POST /api/command {how}", app.post("/api/command", seen, headers=headers))
    app.settle()
    golden.note("the message is still unread", world.row(lunch)["seen"])
    for path in SENDS:
        golden.record(f"POST {path} without an Origin", app.post(path, {}, headers={"Origin": None}))
    golden.record("POST /api/no-such-route", app.post("/api/no-such-route", {}))
    golden.record("POST /api/accounts/no-such-action", app.post("/api/accounts/no-such-action", {}))


def test_the_size_cap_and_malformed_bodies(app, golden):
    for label, path, length in (("a control route over 1 MB", "/api/places", (1 << 20) + 1),
                                ("the send route over 38 MB", "/api/send", (38 << 20) + 1),
                                ("a command over 38 MB", "/api/command", (38 << 20) + 1)):
        status, text = raw_post(app, path, headers={"Content-Length": str(length)})
        golden.note(f"{label}: {path}", {"status": status, "body": text})
    status, text = raw_post(app, "/api/command", b"not json")
    golden.note("a body that isn't JSON", {"status": status, "body": text})
    status, text = raw_post(app, "/api/command", b"[1, 2]")
    golden.note("a JSON body that isn't an object", {"status": status, "body": text})
    golden.record("an id that isn't a number", app.post("/api/outbox/retry", {"id": "x"}))
    golden.record("a missing id", app.post("/api/outbox/cancel", {}))


@pytest.mark.parametrize("length", ["-1", "lots"])
def test_a_length_that_isnt_one_is_refused_before_any_route_runs(app, world, length):
    """A Content-Length that isn't a length is broken HTTP, so the server answers 400 before a route
    sees the request. The route never runs: it would answer 200.

    No body follows the headers. The server closes the connection as it answers, and a body it never
    read would make that close a reset, which can cut its answer off before the test reads it."""
    since = world.mark()
    status, _ = raw_post(app, "/api/command", b"", headers={"Content-Length": length})
    assert status == 400
    assert world.writes(since) == []


def test_a_guarded_post_changes_nothing_on_the_server(app, world):
    since = world.mark()
    receipt = world.copy("ada-inbox-05-receipt.eml")
    trashed, archived = (about(receipt, "file", verb=verb) for verb in ("trash", "archive"))
    assert app.post("/api/command", trashed, headers={"X-CSRF-Token": None}).status == 403
    app.settle()
    assert app.post("/api/command", archived, headers={"Host": "evil.example.test"}).status == 403
    app.settle()
    assert world.writes(since) == []
    assert world.where("ada-inbox-05-receipt.eml")["server"] == [[w.ADA, "INBOX", 5, []]]


def test_a_post_is_refused_before_its_body_is_read(app):
    """The perimeter runs ahead of any route, so a refused POST costs no read."""
    conn = http.client.HTTPConnection("127.0.0.1", app.port, timeout=5)
    try:
        conn.putrequest("POST", "/api/command", skip_host=True, skip_accept_encoding=True)
        for k, v in {"Host": f"127.0.0.1:{app.port}", "Origin": app.origin, "Sec-Fetch-Site": "same-origin",
                     "Content-Type": "application/json", "Content-Length": "1000"}.items():
            conn.putheader(k, v)
        conn.endheaders()
        r = conn.getresponse()
        assert (r.status, json.loads(r.read())) == (403, problems.blank(403, "bad or missing CSRF token"))
    finally:
        conn.close()
