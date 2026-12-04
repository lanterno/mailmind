"""A failure says what went wrong in words of its own, and never what failed said: an IMAP server's refusal, an SMTP
reply or an AI provider's error can hold a login, a key or an address, and a mail server is someone else's to word. Here
each is made to carry a secret, every route is asked, twice, and neither an answer nor a line of the server's log may
hold it. The routes come from api/openapi.json (support/route_tables.py), so one added tomorrow is walked with no edit.

What is planted, and where it is looked for:

- a phrase of the test's own (SECRET) in what a mail server says, beside the account's password, which a server could
  quote back: in every answer, its headers too, and in every log;
- a provider's key, quoted back in the provider's error: the same. What else a provider says may be told, cut short
  (docs/security.md), so only the key is held out;
- an address no account has (PLANTED), in a path, a query and a body: in no refusal, and in no log.

The world's own canaries (support/canaries.py: the accounts' passwords, the providers' keys) are looked for in every
answer and log as each test ends, so a walk here is watched for those as well. core/crates/mm-claude/tests/api.rs and
mm-openai/tests/chat.rs hold a key taken out of what a provider said, and core/crates/mm-server/tests/panics.rs a panic
logged by its place and never its message; a route made to fail from inside is theirs, since the server is a program here.
"""
import glob
import json
import os
from datetime import timedelta
from urllib.parse import quote, urlencode

import pytest

import route_tables
from fakes import anthropic_api as fa
from fakes import openai_api as fo
from fixtures import world as w

SECRET = "hunter2-secret-token"
PLANTED = "leak.canary@example.test"
RECEIPT = "ada-inbox-05-receipt.eml"
# What never ends, or isn't an answer about anything: the event stream, and the page, which reads no mail.
NOT_WALKED = {("GET", "/api/events"), ("GET", "/")}
# Asked last: it takes the account the other routes are asked about.
LAST = ("POST", "/api/accounts/delete")


def every_route():
    """Every route but LAST: the GETs, then the POSTs, those that change an account or a folder after the rest, so the
    walk still has both to ask about."""
    routes = route_tables.paths() - NOT_WALKED - {LAST}

    def late(route):
        method, path = route
        return (method == "POST", path.startswith(("/api/accounts/", "/api/folders/", "/api/preferences")), path)
    return sorted(routes, key=late)


def query_for(copy, account=w.ADA, addr="lin@example.test"):
    return "?" + urlencode({"account": account, "folder": copy["folder"], "key": copy["key"], "uid": copy["uid"],
                            "part_id": 1, "addr": addr, "q": "lunch", "thread_id": "t", "kind": "all", "format": "eml",
                            "days": 7, "limit": 5, "token": addr, "provider": "anthropic"})


def body_for(copy, account=w.ADA, addr="lin@example.test", **more):
    """A body with something for any route to go on, so that as many as can get as far as a server: `copy` names the
    message and its copy in INBOX each way a route asks for one."""
    key = copy["key"]
    return {"key": key, "uid": copy["uid"], "copies": [copy], "rows": [copy], "original_key": key, "account": account,
            "email": account, "folder": copy["folder"], "seen": True, "flagged": True, "id": 1, "thread_id": "t",
            "to": [addr], "subject": "Hi", "text": "Hello", "mode": "new", "dry_run": False, "token": addr,
            "verdict": "keep", "cmd": "archive what lin sent", "question": "what did lin say", "q": "lunch",
            "preset": "tomorrow", "from_addr": addr, "senders": [addr], "address": addr, "do_unsubscribe": False,
            "tone": "shorter", "instruction": "shorter", "plan": "none", "draft_id": 1, "name": "v", "action": "keep",
            "dest": "Archive", "allow": True, **more}


def holds(r, *secrets):
    """Which of `secrets` an answer holds, in its body or a header."""
    body = r.body
    text = json.dumps(body, ensure_ascii=False) if isinstance(body, (dict, list)) else bytes(body).decode("utf-8", "replace")
    text += json.dumps(r.headers)
    return [s for s in secrets if s in text]


def walk(app, routes, query, body, secrets, refusals_only=False):
    """Ask each route, and say which answers held a secret: {(method, path): (status, what it held)}."""
    leaks = {}
    for method, path in routes:
        r = app.post(path, body) if method == "POST" else app.get(path + query)
        found = holds(r, *secrets) if r.status >= 400 or not refusals_only else []
        if found:
            leaks[method, path] = (r.status, found)
    return leaks


def in_logs(app, world, *secrets):
    """Which of `secrets` a log holds, as "<secret> in <file>": the server's own output, and the log in its home."""
    app.settle()
    found = []
    for path in [app.log_path, *sorted(glob.glob(os.path.join(glob.escape(str(world.dir)), "mailmind.log*")))]:
        with open(path, "rb") as f:
            data = f.read()
        found += [f"{s} in {os.path.basename(str(path))}" for s in secrets if s.encode() in data]
    return found


def walked_twice(app, world, secrets, copy=None):
    """Every route asked, and asked again for what the first pass left behind to be read back; then the one that takes
    the account away. The answers that held a secret."""
    copy = copy or world.copy(RECEIPT)
    routes = every_route()
    assert ("POST", "/api/send") in routes and ("GET", "/api/digest") in routes and len(routes) > 100
    first = walk(app, routes, query_for(copy), body_for(copy), secrets)
    app.settle()
    again = walk(app, routes, query_for(copy), body_for(copy), secrets)
    last = walk(app, [LAST], "", body_for(copy), secrets)
    return {**first, **again, **last}


def test_the_walk_sees_what_an_answer_and_a_log_hold(app, world):
    """So that a clean walk below means a clean walk: an address the accounts' list says, and a class the log names,
    are both found."""
    world.server.fail("LOGIN", "NO [UNAVAILABLE] busy", user=w.ADA, times=None)
    copy = world.copy(RECEIPT)
    found = walk(app, every_route(), query_for(copy), body_for(copy), (w.ADA, SECRET))
    assert found[("GET", "/api/accounts")] == (200, [w.ADA]) and SECRET not in str(found)
    assert walk(app, [("GET", "/api/accounts")], "", {}, (w.ADA,), refusals_only=True) == {}
    assert in_logs(app, world, "LoginUnavailable", SECRET) == ["LoginUnavailable in server.log"]


# ── a mail server's own words ────────────────────────────────────────────────────────────────────

MAILBOX_COMMANDS = ("LIST", "SELECT", "EXAMINE", "STATUS", "UID SEARCH", "UID FETCH", "UID STORE", "UID MOVE", "UID COPY",
                    "UID EXPUNGE", "APPEND", "NOOP", "CREATE", "DELETE", "RENAME")
# A login refused is held back until the account changes, so only the first try hears it; one the server can't take
# for now is tried again by each route that needs the server.
IMAP_REFUSES = {"a login": (("LOGIN",), "NO [AUTHENTICATIONFAILED]"),
                "a login, for now": (("LOGIN",), "NO [UNAVAILABLE]"),
                "every mailbox command": (MAILBOX_COMMANDS, "NO [SERVERBUG]"),
                "every mailbox command, as bad": (MAILBOX_COMMANDS, "BAD"),
                "only a move": (("UID MOVE", "UID COPY"), "NO [CANNOT]")}


@pytest.mark.parametrize("refuses", sorted(IMAP_REFUSES))
def test_what_an_imap_server_says_stays_out_of_every_answer_and_the_log(app, world, refuses):
    """The account's password goes on the wire at each login, so a server could say it back: nothing of it may come
    back either."""
    commands, status = IMAP_REFUSES[refuses]
    password = w.PASSWORDS[w.ADA]
    for command in commands:
        world.server.fail(command, f"{status} {SECRET} {password}", times=None)
    refused_before = len(world.server.commands)
    assert walked_twice(app, world, (SECRET, password)) == {}
    assert in_logs(app, world, SECRET, password) == []
    heard = {c["command"] for c in world.server.commands[refused_before:]}
    assert heard & set(commands), "the walk reached the server, so it was told the secret"


def test_what_an_imap_server_says_of_a_folder_stays_out_too(app, world):
    """A refusal that names the folder gone is read for its code alone."""
    for command in ("SELECT", "EXAMINE", "STATUS"):
        world.server.fail(command, f"NO [NONEXISTENT] {SECRET} no such mailbox", times=None)
    assert walked_twice(app, world, (SECRET,)) == {}
    assert in_logs(app, world, SECRET) == []


SMTP_REFUSES = {"AUTH": "535 5.7.8", "MAIL": "550 5.7.1", "RCPT": "550 5.1.1", "DATA": "554 5.6.0", "EHLO": "421 4.3.2",
                "DATA-END": "552 5.3.4"}


@pytest.mark.parametrize("command", sorted(SMTP_REFUSES))
def test_what_an_smtp_server_says_stays_out_of_every_answer_and_the_log(app, world, command):
    password = w.PASSWORDS[w.ADA]
    world.smtp.fail(command, f"{SMTP_REFUSES[command]} {SECRET} {password}", times=None)
    sent = app.post("/api/send", {"account": w.ADA, "mode": "new", "to": ["lin@example.test"], "subject": "Hi",
                                  "text": "Hello", "idempotency_key": "k-scrub"})
    assert sent.json["ok"], sent.json
    app.clock.shift(timedelta(seconds=sent.json["undo_seconds"] + 1))
    app.work("outbox")
    assert world.smtp.messages == [] and world.smtp.commands_for(command.split("-")[0])
    copy = world.copy(RECEIPT)
    gets = [route for route in every_route() if route[0] == "GET"]
    assert walk(app, gets, query_for(copy), {}, (SECRET, password)) == {}
    for path in ("/api/outbox/retry", "/api/outbox/sendnow", "/api/accounts/test"):
        assert walk(app, [("POST", path)], "", body_for(copy), (SECRET, password)) == {}
    app.clock.shift(timedelta(hours=1))
    app.work("outbox")                                         # a second try, and what it left read back
    assert walk(app, gets, query_for(copy), {}, (SECRET, password)) == {}
    assert in_logs(app, world, SECRET, password) == []


# ── what an AI provider says ─────────────────────────────────────────────────────────────────────

@pytest.mark.parametrize("status, kind", [(400, "invalid_request_error"), (401, "authentication_error"),
                                          (403, "permission_error"), (404, "not_found_error")])
def test_a_key_the_claude_api_quotes_back_stays_out_of_every_answer_and_the_log(app, world, ai, status, kind):
    """It may quote the key back, whole, in words and in what isn't words."""
    ai.responder = lambda req: fa.error(status, kind, f"invalid x-api-key {ai.KEY} ({json.dumps({'key': ai.KEY})})")
    assert walked_twice(app, world, (ai.KEY,)) == {}
    assert ai.requests, "the walk reached the API, so it was told the key"
    assert in_logs(app, world, ai.KEY) == []
    said = app.get("/api/digest")
    assert said.status == 200 and not holds(said, ai.KEY)


@pytest.mark.parametrize("status", [400, 401, 403])
def test_a_key_another_provider_quotes_back_stays_out_of_every_answer_and_the_log(app, world, openai_api, status):
    assert app.post("/api/ai/key", {"provider": "compatible", "key": fo.KEY}).status == 200
    chosen = app.post("/api/preferences", {"ai_provider": "compatible", "ai_base_url": openai_api.url,
                                           "ai_model": "mixtral-9x", "ai_enabled": True})
    assert chosen.status == 200, chosen.json
    openai_api.queue(*[fo.error(status, f"Incorrect API key provided: {fo.KEY}. " + json.dumps({"key": fo.KEY}))] * 400)
    assert walked_twice(app, world, (fo.KEY,)) == {}
    assert openai_api.chats, "the walk reached the service, so it was told the key"
    assert in_logs(app, world, fo.KEY) == []


# ── an address in what was asked ─────────────────────────────────────────────────────────────────

def test_an_address_in_a_path_a_query_or_a_body_is_in_no_refusal_and_no_log(app, world):
    """A route that can't do what was asked says so in its own words, never the request's; and the log holds no
    address, whoever's it is."""
    copy = world.copy(RECEIPT)
    routes = every_route()
    asked = quote(PLANTED)
    paths = [f"/api/{asked}", f"/api/message/{asked}/body.html", f"/api/accounts/{asked}", f"/m/{asked}/INBOX",
             f"/m/{asked}", f"/p/{asked}", f"/next/{asked}", f"/brief/{asked}", f"/assets/{asked}", f"/{asked}",
             f"/api/no-such-route?account={asked}"]
    leaks = walk(app, [("GET", path) for path in paths] + [("POST", path) for path in paths if path.startswith("/api/")],
                 "", body_for(copy, account=PLANTED, addr=PLANTED), (PLANTED,), refusals_only=True)
    # The page opened at a readable path is the page: the place it is to open at is the person's own typing, handed back.
    leaks.update(walk(app, routes, query_for(copy, account=PLANTED, addr=PLANTED),
                      body_for(copy, account=PLANTED, addr=PLANTED), (PLANTED,), refusals_only=True))
    leaks.update(walk(app, routes, query_for(copy, addr=PLANTED), body_for(copy, addr=PLANTED), (PLANTED,),
                      refusals_only=True))
    assert leaks == {}
    assert in_logs(app, world, PLANTED, asked) == []


def test_the_log_of_a_walk_over_failing_servers_holds_no_address_of_the_worlds(app, world):
    """The log holds no address (docs/security.md): each account's, and each one the walk named, is looked for after
    every route has failed against a server that refuses everything."""
    world.server.fail("LOGIN", "NO [UNAVAILABLE] busy", times=None)
    world.smtp.fail("AUTH", "535 5.7.8 no", times=None)
    walked_twice(app, world, ())
    assert in_logs(app, world, w.ADA, w.BEA, w.CY, "lin@example.test") == []
