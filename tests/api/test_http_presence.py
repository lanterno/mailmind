"""Who counts as being here (core/crates/mm-server/src/assistant_wiring.rs, `Assistant::touched`). Writing a reply ahead
waits for someone who did something in the last 45 minutes, so whether the fake AI is asked for one says whether the server
counted anyone.

What a person does counts: something asked to be done, or a message opened. A window left open reads all it shows again as
mail changes, opens its lists again or has them hear the change, and keeps the places it knows, all with nobody at it, so
none of that does; nor does asking how the app is doing, nor a request the perimeter turns away."""
from datetime import timedelta
from urllib.parse import urlencode

import pytest

from contract import named
from fakes import anthropic_api as fa
from fixtures import world as w
from server_constants import PRESENCE_SECONDS

RECEIPT = "ada-inbox-05-receipt.eml"
ANSWERED = "cy-inbox-02-thread-end.eml"      # the message whose reply is written ahead
NOW_TS = 1_793_620_800          # conftest.NOW, as the server's clock counts it
NEEDS_YOU = {"summary": "Wants an answer.", "importance": 5, "category": "action-needed", "action": "Reply today"}
ACCOUNT = urlencode({"account": w.ADA})
# What a window left open asks again as mail changes, or on its own.
READ_ALONE = [
    "/api/digest", "/api/accounts", "/api/preferences", "/api/views", "/api/stats", "/api/outbox", "/api/pending",
    "/api/upcoming", "/api/tidy", "/api/briefing", "/api/review", "/api/tasks", "/api/folders/across",
    f"/api/folders?{ACCOUNT}", f"/api/labels?{ACCOUNT}", f"/api/screener?{ACCOUNT}",
    "/api/debug/health", "/api/debug/jobs", "/api/debug/ai",
]


@pytest.fixture
def drafted(app, world, ai):
    """Whether the reply asked for ahead was written, asked once the requests made here say no more that someone is: only
    what the test does before it asks can."""
    ai.responder = lambda req: fa.answer(NEEDS_YOU) if req.prompt.startswith("You are triaging ONE email") else None
    app.work("assess")
    assert app.post("/api/preferences", {"draft_ahead": True}).status == 200
    ai.requests.clear()
    app.clock.shift(timedelta(seconds=PRESENCE_SECONDS + 60))
    ahead = "/api/ai/draft-ahead?" + urlencode(world.copy(ANSWERED))

    def ask():
        assert app.get(ahead).json["status"] == "generating"
        app.settle()
        return len(ai.requests) == 1
    return ask


def test_what_a_window_asks_with_nobody_at_it_says_nobody_is_here(app, world, drafted):
    copy = world.copy(RECEIPT)
    for path in [*READ_ALONE, "/api/message/body?" + urlencode({**copy, "prefetch": 1}),
                 "/api/thread?" + urlencode(world.whole(ANSWERED)["conversation"])]:
        assert app.get(path).status == 200, path
    view = app.open("folder", account=w.ADA, folder="INBOX", grouped=False).json["view"]
    for path, body in [
            ("/api/view/show", {"view": view, "shown": {"first": 0, "count": 5}}), ("/api/view/hear", {"view": view}),
            ("/api/view/close", {"view": view}),
            ("/api/view/row", {"account": w.ADA, "folder": "INBOX", "uid": copy["uid"]}),      # a notification's
            ("/api/briefing/since", {"since": NOW_TS + PRESENCE_SECONDS}), ("/api/places", {"places": []})]:
        assert app.post(path, body).status == 200, path
    assert not drafted()


def test_a_request_the_perimeter_turns_away_says_nobody_is_here(app, world, drafted):
    """Another site's refused POSTs mustn't keep the AI writing."""
    seen = {"command": "flag", "flag": "seen", "on": True, "rows": [named(world.copy(RECEIPT))]}
    assert app.post("/api/command", seen, headers={"X-CSRF-Token": None}).status == 403
    assert app.post("/api/command", seen, headers={"Host": "evil.example.test"}).status == 403
    assert app.post("/api/send", {}, headers={"Origin": None}).status == 403
    assert not drafted()


@pytest.mark.parametrize("does", ["a command", "a message opened"])
def test_what_a_person_does_says_they_are_here(app, world, drafted, does):
    copy = world.copy(RECEIPT)
    done = {"a command": lambda: app.flag("seen", copy),
            "a message opened": lambda: app.get("/api/message/body.html?" + urlencode(copy))}[does]()
    assert done.status == 200
    assert drafted()
