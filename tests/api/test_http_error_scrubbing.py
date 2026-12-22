"""A failure says what went wrong in words of its own, and never what failed said: an IMAP server's refusal, an SMTP
reply or an AI provider's error can hold a login, a key or an address, and a mail server is someone else's to word. Here
each is made to carry a secret, every route is asked, twice, and neither an answer, nor an event, nor a line of the
server's log may hold it. The routes come from api/openapi.json (support/route_tables.py), so one added tomorrow is
walked with no edit.

A change to mail is answered once it is accepted, and its server is asked after. So the calls the document leaves to the
core's contract (test_http_request_bodies.py's `calls`) are walked apart: each is asked about something that is there
for it (`There`) and followed until its server has answered, and a test whose server refuses says which of them it
refused. A call that no longer gets that far fails the test, which would else be clean for want of anything to leak.

What is planted, and where it is looked for:

- a phrase of the test's own (SECRET) in what a mail server says, beside the account's password, which a server could
  quote back: in every answer, its headers too, in every event and in every log;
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

import problems
import route_tables
from api.test_http_request_bodies import calls, left_to_the_contract
from contract import NOWHERE, copy_of
from event_stream import Stream
from fakes import anthropic_api as fa
from fakes import openai_api as fo
from fixtures import world as w

SECRET = "hunter2-secret-token"
PLANTED = "leak.canary@example.test"
RECEIPT = "ada-inbox-05-receipt.eml"
# Not asked with the rest: the event stream, which never ends and is listened to meanwhile, the page, which reads no
# mail, and the contract's calls, which `walk_contract` asks.
APART = {("GET", "/api/events"), ("GET", "/"), *(("POST", path) for path in left_to_the_contract())}
# Asked last: it takes the account the other routes are asked about.
LAST = ("POST", "/api/accounts/delete")


def every_route():
    """Every route but LAST and those APART: the GETs, then the POSTs, those that change an account or a folder after
    the rest, so the walk still has both to ask about."""
    routes = route_tables.paths() - APART - {LAST}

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
    message and its copy in INBOX each way a route asks for one. `addr` goes wherever a person's own words do."""
    return {**copy, "original_key": copy["key"], "account": account, "email": account, "on": True, "id": 1,
            "thread_id": "t", "to": [addr], "subject": "Hi", "text": "Hello", "mode": "new", "dry_run": False,
            "token": addr, "verdict": "keep", "cmd": "archive what lin sent", "question": "what did lin say", "q": "lunch",
            "from_addr": addr, "senders": [addr], "address": addr, "do_unsubscribe": False, "tone": "shorter",
            "instruction": "shorter", "plan": "none", "draft_id": 1, "name": "v", "verb": "create", "allow": True, **more}


def holds(r, *secrets):
    """Which of `secrets` an answer holds, in its body or a header."""
    body = r.body
    text = body.decode("utf-8", "replace") if isinstance(body, bytes) else json.dumps(body, ensure_ascii=False)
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


# The commands that lift what another did, which `calls` asks right before each.
LIFTS = {"unsnooze", "unmute", "dismiss_follow_up"}


class There:
    """What the contract's calls are asked about, so that each finds it there. Each has a message of its own, unread in
    Bea's Inbox, but one that lifts what the call before it did (`LIFTS`), asked about that one's; and she filed three
    more before the walk: one landed, for an Undo to bring back, one her server refused, for a Retry, and one's answer
    never came, for a Discard, which has to ask the server where it is.

    It is Bea's mail, as the other routes are asked about Ada's: a login refused is held back until its account changes,
    so with one account the first to need the server would keep the rest from hearing it."""

    def __init__(self, app, world):
        self.app = app
        for n in range(3 + 2 * len(calls())):
            world.server.deliver(w.BEA, "INBOX", w.variant(RECEIPT, Message_ID=f"<walked-{n}@example.test>",
                                                           Subject=f"Walked {n}"))
        world.sync(w.BEA, "INBOX")
        self.copies = iter([copy_of(row) for row in app.folder(w.BEA) if row["subject"].startswith("Walked")])
        self.landed = self.filed()
        for command in ("UID MOVE", "UID COPY"):
            world.server.fail(command, user=w.BEA)
        self.filed()
        world.server.drop_after("UID MOVE", user=w.BEA)
        self.filed()
        tray = {item["state"]: item["id"] for item in app.get("/api/pending").json["items"]}
        self.refused, self.unheard = tray["error"], tray["queued"]

    def filed(self):
        """The next message archived, its try over: the group that takes it back."""
        r = self.app.file("archive", next(self.copies))
        self.app.settle()
        return r.json["undo_group"]

    def asks(self, said, **names):
        """Each of the contract's calls about what is there for it, with `said` for a person's own words."""
        asks = []
        for n, (_, body) in enumerate(calls()):
            if body.get("command") not in LIFTS:
                copy = next(self.copies)
            asks.append(calls(copy, w.BEA, said, **names)[n])
        return asks

    def both_ways(self, addr):
        """Each of the contract's calls twice: about what is there for it, and about a folder, a view, a group and a
        change that aren't."""
        view = self.app.open("inboxes").json["view"]
        there = self.asks("Archive", view=view, group=self.landed, retried=self.refused, discarded=self.unheard)
        # A discard goes first: the queue's worker has its turn after each call, and would take the change it is about.
        return sorted([*there, *self.asks(addr)], key=lambda ask: ask[1].get("command") != "discard_change")


def name_of(path, body):
    """A call of the contract's as a test names it: a command by its word, a snooze's with how it says when (`snooze
    until`), and a view's call by its own, an opening's with the list's kind (`open folder`)."""
    if "command" in body:
        return " ".join([body["command"], *body.get("when", ())])
    return " ".join([path.rsplit("/", 1)[1], *([body["list"]["kind"]] if "list" in body else ())])


SERVER = "its server refused it"


def walk_contract(app, world, asks, secrets, refuses=(), refusals_only=False):
    """Ask each of `asks`, the contract's calls as (path, body), and follow each to its end: its try, which comes after
    its answer, and a turn of the queue's worker. Says which answers held a secret, as `walk` does, and what each call
    met: {its name: the statuses it was answered, or SERVER where its server heard a command it `refuses`}."""
    leaks, met = {}, {}
    for path, body in asks:
        since = world.mark()
        r = app.post(path, body)
        app.settle()
        app.work("commands")
        assert r.body != problems.BAD_REQUEST, (path, body)
        found = holds(r, *secrets) if r.status >= 400 or not refusals_only else []
        if found:
            leaks["POST", path] = (r.status, found)
        refused = any(c["command"] in refuses for c in world.server.commands[since:])
        met.setdefault(name_of(path, body), set()).add(SERVER if refused else r.status)
    return leaks, met


def in_logs(app, world, *secrets):
    """Which of `secrets` a log holds, as "<secret> in <file>": the server's own output, and the log in its home."""
    app.settle()
    found = []
    for path in [app.log_path, *sorted(glob.glob(os.path.join(glob.escape(str(world.dir)), "mailmind.log*")))]:
        with open(path, "rb") as f:
            data = f.read()
        found += [f"{s} in {os.path.basename(str(path))}" for s in secrets if s.encode() in data]
    return found


def told(app, stream):
    """All the event stream has said, up to the last event there is."""
    last, said = app.high_water(), []
    while not said or not said[-1].startswith(f"id: {last}\n"):
        said.append(stream.event())
    return "\n".join(said)


def walked_twice(app, world, secrets, there=None, refuses=()):
    """The contract's calls asked, then every other route, twice, the second time for what all of them left behind to be
    read back; then the one that takes the account away. The answers that held a secret, the event stream's among them,
    and what each of the contract's calls met."""
    copy, routes, stream = world.copy(RECEIPT), every_route(), Stream(app)
    assert {("GET", "/api/digest"), ("POST", "/api/send")} <= set(routes) and len(routes) > 100
    asks = (there or There(app, world)).both_ways("lin@example.test")
    leaks, met = walk_contract(app, world, asks, secrets, refuses)
    for _ in range(2):
        leaks.update(walk(app, routes, query_for(copy), body_for(copy), secrets))
        app.settle()
    leaks.update(walk(app, [LAST], "", body_for(copy), secrets))
    events = told(app, stream)
    stream.close()
    if found := [s for s in secrets if s in events]:
        leaks["GET", "/api/events"] = (stream.status, found)
    return leaks, met


def test_the_walk_sees_what_an_answer_an_event_and_a_log_hold(app, world):
    """So that a clean walk below means a clean walk: an address the accounts' list, a row and an event say, and a class
    the log names, are all found."""
    there = There(app, world)
    world.server.fail("LOGIN", "NO [UNAVAILABLE] busy", times=None)
    world.server.end_connections()
    found, _ = walked_twice(app, world, (w.BEA, SECRET), there)
    for route in (("GET", "/api/accounts"), ("POST", "/api/view/open"), ("GET", "/api/events")):
        assert found[route] == (200, [w.BEA]), route
    assert SECRET not in str(found)
    assert walk(app, [("GET", "/api/accounts")], "", {}, (w.BEA,), refusals_only=True) == {}
    assert in_logs(app, world, "LoginUnavailable", SECRET) == ["LoginUnavailable in server.log"]


# ── a mail server's own words ────────────────────────────────────────────────────────────────────

MAILBOX_COMMANDS = ("LIST", "SELECT", "EXAMINE", "STATUS", "UID SEARCH", "UID FETCH", "UID STORE", "UID MOVE", "UID COPY",
                    "UID EXPUNGE", "APPEND", "NOOP", "CREATE", "DELETE", "RENAME")
# The contract's calls that ask a mail server: the commands that move mail there, those that mark it, and a folder's
# list opened.
MOVES = {"file", "move", "undo", "retry_change", "discard_change"}
MARKS = {"flag", "opened", "mute"}
ASKS = MOVES | MARKS | {"open folder"}
# What the server refuses, how it says so, and which of the contract's calls it refuses.
IMAP_REFUSES = {
    # A login refused is held back until the account changes, so only the first call to need the server hears it; one
    # the server can't take for now is tried again by each.
    "a login": (("LOGIN",), "NO [AUTHENTICATIONFAILED]", {"discard_change"}),
    "a login, for now": (("LOGIN",), "NO [UNAVAILABLE]", ASKS),
    "every mailbox command": (MAILBOX_COMMANDS, "NO [SERVERBUG]", ASKS),
    "every mailbox command, as bad": (MAILBOX_COMMANDS, "BAD", ASKS),
    "a folder, as gone": (("SELECT", "EXAMINE", "STATUS"), "NO [NONEXISTENT]", ASKS),
    "only a move": (("UID MOVE", "UID COPY"), "NO [CANNOT]", MOVES),
    "only a mark": (("UID STORE",), "NO [CANNOT]", MARKS)}


@pytest.mark.parametrize("refuses", sorted(IMAP_REFUSES))
def test_what_an_imap_server_says_stays_out_of_every_answer_event_and_log(app, world, refuses):
    """The account's password goes on the wire at each login, so a server could say it back: nothing of it may come
    back either. A refusal that names the folder gone is read for its code alone."""
    commands, status, calls_refused = IMAP_REFUSES[refuses]
    passwords = (w.PASSWORDS[w.ADA], w.PASSWORDS[w.BEA])
    there = There(app, world)
    for command in commands:
        world.server.fail(command, " ".join([status, SECRET, *passwords]), times=None)
    world.server.end_connections()                                       # so that the next to ask logs in again
    since = world.mark()
    leaks, met = walked_twice(app, world, (SECRET, *passwords), there, commands)
    assert leaks == {}
    assert in_logs(app, world, SECRET, *passwords) == []
    # Each of the contract's calls that asks a server was refused by it, and none was asked only about what isn't there.
    assert {call for call, how in met.items() if SERVER in how} == calls_refused
    assert {call for call, how in met.items() if how == {404}} == set()
    assert met["snooze until"] == {400}                                  # a time that is none: the core's own refusal
    # Ada's server refused the other routes too, but for a mark, which only the contract's calls have to make.
    others = {c["command"] for c in world.server.commands[since:] if c["user"] == w.ADA}
    assert others & set(commands) or calls_refused == MARKS


SMTP_REFUSES = {"AUTH": "535 5.7.8", "MAIL": "550 5.7.1", "RCPT": "550 5.1.1", "DATA": "554 5.6.0", "EHLO": "421 4.3.2",
                "DATA-END": "552 5.3.4"}


@pytest.mark.parametrize("command", sorted(SMTP_REFUSES))
def test_what_an_smtp_server_says_stays_out_of_every_answer_event_and_log(app, world, command):
    password, stream = w.PASSWORDS[w.ADA], Stream(app)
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
    events = told(app, stream)
    stream.close()
    assert SECRET not in events and password not in events
    assert in_logs(app, world, SECRET, password) == []


# ── what an AI provider says ─────────────────────────────────────────────────────────────────────

@pytest.mark.parametrize("status, kind", [(400, "invalid_request_error"), (401, "authentication_error"),
                                          (403, "permission_error"), (404, "not_found_error")])
def test_a_key_the_claude_api_quotes_back_stays_out_of_every_answer_and_the_log(app, world, ai, status, kind):
    """It may quote the key back, whole, in words and in what isn't words."""
    ai.responder = lambda req: fa.error(status, kind, f"invalid x-api-key {ai.KEY} ({json.dumps({'key': ai.KEY})})")
    leaks, _ = walked_twice(app, world, (ai.KEY,))
    assert leaks == {}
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
    leaks, _ = walked_twice(app, world, (fo.KEY,))
    assert leaks == {}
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
    # The contract's calls, the address wherever a person's words go: about mail that is there, about mail that isn't,
    # and then of an account that isn't either.
    asks = [*There(app, world).asks(PLANTED), *calls(NOWHERE, w.ADA, PLANTED), *calls(NOWHERE, PLANTED, PLANTED)]
    refused, met = walk_contract(app, world, asks, (PLANTED,), refusals_only=True)
    assert {**leaks, **refused} == {}
    assert in_logs(app, world, PLANTED, asked) == []
    # Each was refused with the address in hand, but for a list opened: one that holds nothing is empty, not refused.
    assert {call for call, how in met.items() if how == {200}} == {call for call in met if call.startswith("open ")}


def test_the_log_of_a_walk_over_failing_servers_holds_no_address_of_the_worlds(app, world):
    """The log holds no address (docs/security.md): each account's, and each one the walk named, is looked for after
    every route has failed against a server that refuses everything."""
    there = There(app, world)
    world.server.fail("LOGIN", "NO [UNAVAILABLE] busy", times=None)
    world.server.end_connections()
    world.smtp.fail("AUTH", "535 5.7.8 no", times=None)
    walked_twice(app, world, (), there)
    assert in_logs(app, world, w.ADA, w.BEA, w.CY, "lin@example.test") == []
