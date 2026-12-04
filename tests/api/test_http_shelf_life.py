"""A sender's shelf life over HTTP: `POST /api/rules` with `expire` gives a sender or a domain one, changes it and clears
it, and `GET /api/rules/expiry` says what the next round of the expiry rules would send to Trash under one, read off the
mail servers as the round reads them. core/crates/mm-curation/tests/expiry.rs holds the use cases on fakes, and
core/crates/mm-server/tests/shelf_life.rs what the routes refuse.
"""
import json
from datetime import timedelta
from urllib.parse import quote

import conftest
import problems
import stored as store
from fixtures import world as w

LOOM = "news@loom.example.test"
NEWSLETTER = "ada-inbox-03-newsletter.eml"      # arrived 28 October at 07:00, 125 hours before the suite's clock
NOT_A_SENDER = "A rule names one address, such as name@example.com, or one domain, such as example.com."
NOT_HOURS = "A shelf life is a whole number of hours, 1 or more."


def shelf_life(app, token, hours):
    r = app.post("/api/rules", {"token": token, "verdict": "expire", "hours": hours})
    assert r.status == 200, r.json
    return r.json


def preview(app, token, hours):
    r = app.get(f"/api/rules/expiry?token={quote(token)}&hours={hours}")
    assert r.status == 200, r.json
    return r.json


def issue(world, n, hours_ago):
    """One more issue of the newsletter in Ada's Inbox on the server, arrived `hours_ago` hours before the suite's clock."""
    raw = w.variant(NEWSLETTER, Message_ID=f"<issue-{n}@loom.example.test>", Subject=f"Issue {n}")
    return world.server.deliver(w.ADA, "INBOX", raw, when=conftest.NOW - timedelta(hours=hours_ago))


def kept():
    """The shelf lives the rules document holds, as the server wrote them."""
    text = store.document("rules")
    return json.loads(text)["expire_hours"] if text else {}


def folder_of(world, message_id):
    return [where[1] for where in world.where_id(message_id)]


def test_a_shelf_life_is_set_listed_changed_and_cleared(app, world):
    since = world.mark()
    set_ = shelf_life(app, " News@Loom.example.test ", 48)
    assert (set_["token"], set_["placed_in"], set_["rules"]["expire_hours"]) == (LOOM, "expire_hours", {LOOM: 48})
    assert app.get("/api/rules").json["rules"]["expire_hours"] == {LOOM: 48} == kept()
    shelf_life(app, "loom.example.test", 720)
    shelf_life(app, LOOM, 24)                                                   # in place of the 48
    assert app.get("/api/rules").json["rules"]["expire_hours"] == {LOOM: 24, "loom.example.test": 720} == kept()
    cleared = shelf_life(app, LOOM, 0)
    assert (cleared["placed_in"], cleared["rules"]["expire_hours"]) == (None, {"loom.example.test": 720})
    assert kept() == {"loom.example.test": 720}
    # The rule book alone changed: no mail moves until a round, and the newsletter is where it was.
    assert world.writes(since) == []
    assert folder_of(world, w.message_id(NEWSLETTER)) == ["INBOX"]


def test_a_shelf_life_and_a_keep_leave_each_other_alone(app):
    assert app.post("/api/rules", {"token": LOOM, "verdict": "keep"}).status == 200
    shelf_life(app, LOOM, 48)
    removed = app.post("/api/rules", {"token": LOOM, "verdict": "remove"}).json["rules"]
    assert (removed["keep_senders"], removed["expire_hours"]) == ([], {LOOM: 48})
    app.post("/api/rules", {"token": LOOM, "verdict": "keep"})
    cleared = shelf_life(app, LOOM, 0)["rules"]
    assert (cleared["keep_senders"], cleared["expire_hours"]) == ([LOOM], {})


def test_the_preview_says_what_the_next_round_takes_and_the_round_takes_just_that(app, world):
    fresh, old = issue(world, 220, hours_ago=1), issue(world, 221, hours_ago=72)
    since = world.mark()
    shown = preview(app, LOOM, 48)
    assert (shown["token"], shown["hours"], shown["count"]) == (LOOM, 48, 2)
    # The newest first: the issue of three days ago, then the one the world began with.
    assert shown["examples"] == [
        {"account": w.ADA, "from_addr": LOOM, "subject": "Issue 221", "arrived": "2026-10-30T12:00:00+00:00"},
        {"account": w.ADA, "from_addr": LOOM, "subject": "This week: five new patterns",
         "arrived": "2026-10-28T07:00:00+00:00"}]
    assert shown["results"] == [{"account": w.ADA, "count": 2, "error": None}, {"account": w.BEA, "count": 0, "error": None},
                                {"account": w.CY, "count": 0, "error": None}]
    # It read only, and kept no rule: a round now takes nothing.
    assert world.writes(since) == [] and kept() == {}
    app.work("expire")
    assert world.writes(since) == []

    shelf_life(app, LOOM, 48)
    app.work("expire")
    inbox = world.server.messages(w.ADA, "INBOX")
    assert fresh in inbox and old not in inbox
    assert folder_of(world, "<issue-221@loom.example.test>") == ["Trash"]
    assert folder_of(world, w.message_id(NEWSLETTER)) == ["Trash"]
    assert folder_of(world, "<issue-220@loom.example.test>") == ["INBOX"]
    assert world.where(NEWSLETTER)["db"] == []                                  # and its stored row is forgotten
    assert preview(app, LOOM, 48)["count"] == 0


def test_a_longer_shelf_life_takes_less(app, world):
    issue(world, 221, hours_ago=72)
    # Mail goes once it is older than its shelf life, and at that very age it stays.
    assert [preview(app, LOOM, hours)["count"] for hours in (1, 71, 72, 124, 125)] == [2, 2, 1, 1, 0]


def test_a_domains_preview_leaves_a_senders_own_shelf_life_its_mail(app):
    assert preview(app, "loom.example.test", 48)["count"] == 1
    shelf_life(app, LOOM, 240)                                                  # the sender's own, which keeps it longer
    assert preview(app, "loom.example.test", 48)["count"] == 0
    assert preview(app, LOOM, 48)["count"] == 1                                 # asked of the sender's own, in its place


def test_an_account_whose_server_cant_say_is_named_and_the_others_are_counted(app, world):
    world.server.drop("EXAMINE", user=w.BEA)
    shown = preview(app, LOOM, 48)
    by_account = {r["account"]: r for r in shown["results"]}
    assert shown["count"] == 1 and by_account[w.ADA] == {"account": w.ADA, "count": 1, "error": None}
    assert by_account[w.BEA]["count"] == 0 and by_account[w.BEA]["error"]       # its class, never what the server said
    assert w.BEA not in by_account[w.BEA]["error"]


def test_what_is_no_shelf_life_is_refused_in_words_and_nothing_is_kept(app, world):
    since = world.mark()
    for body, said in (({"verdict": "expire", "hours": 48}, NOT_A_SENDER),
                       ({"token": "loom", "verdict": "expire", "hours": 48}, NOT_A_SENDER),
                       ({"token": f"7 {LOOM}", "verdict": "expire", "hours": 48}, NOT_A_SENDER),
                       ({"token": LOOM, "verdict": "expire"}, NOT_HOURS),
                       ({"token": LOOM, "verdict": "expire", "hours": -1}, NOT_HOURS),
                       ({"token": LOOM, "verdict": "expire", "hours": "soon"}, "bad request")):
        r = app.post("/api/rules", body)
        assert (r.status, r.json) == (400, problems.refused(said)), body
    for asked, said in (("", NOT_A_SENDER), ("?token=loom&hours=48", NOT_A_SENDER), (f"?token={quote(LOOM)}", NOT_HOURS),
                        (f"?token={quote(LOOM)}&hours=0", NOT_HOURS), (f"?token={quote(LOOM)}&hours=soon", "bad request")):
        r = app.get("/api/rules/expiry" + asked)
        assert (r.status, r.json) == (400, problems.refused(said)), asked
    assert kept() == {} and world.mark() == since                               # and no server was asked anything
