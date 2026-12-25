"""What a confirm can't be talked into: a bulk command's plan (POST /api/ai/do-plan, then /api/ai/do-confirm) and a cleanup's
token (GET /api/cleanup/sender, then POST /api/cleanup/execute), sent twice at once, or kept across a restart of the server.

A plan is carried out once, as the change its verb says on each message its preview counted: of confirms that arrive
together, one takes it and each other hears it has gone (the 410). No plan is durable, so a restart ends every one. A cleanup's token is signed with a secret each run draws afresh, so one from
before a restart sends nothing, and its unsubscribe goes out once however many confirms carry the token.

core/crates/mm-assistant/tests/answers.rs holds a plan taken once and its ten minutes, core/crates/mm-curation/tests/cleanup.rs
a token's form and a repeat that fires nothing, and test_http_cleanup.py what a cleanup does. The unsubscribe here is by
mail, the one way out a served app can take in a test, so that what it sent can be counted in the outbox.
"""
import threading
from urllib.parse import urlencode

import pytest

import stored
from contract import keys
from fakes import anthropic_api as fa
from fixtures import world as w

FROM_LIN = "from:lin@example.test in:INBOX"
LUNCH_END = "ada-inbox-02-lunch-confirm.eml"
LOOM = "news@loom.example.test"
NEWSLETTER = "ada-inbox-03-newsletter.eml"
TOGETHER = 4


def preview(app, ai, verb="archive", flt=FROM_LIN, **more):
    ai.queue(fa.answer({"intent": "act", "verb": verb, "filter": flt, **more}))
    answer = app.post("/api/ai/do-plan", {"cmd": f"{verb} that"}).json
    assert answer["intent"] == "act" and answer["count"] > 0, answer
    return answer


def at_once(post):
    """`post` called by TOGETHER threads let go together: what each answered."""
    answers, start = [], threading.Barrier(TOGETHER)

    def one():
        start.wait(10)
        answers.append(post())
    threads = [threading.Thread(target=one) for _ in range(TOGETHER)]
    for t in threads:
        t.start()
    for t in threads:
        t.join(60)
    assert len(answers) == TOGETHER
    return answers


def moved(world, since):
    """Every UID each MOVE since then named, once for each time."""
    return [uid for said in moves(world, since) for uid in said.split(" ")[4].split(",")]


def moves(world, since):
    return [x for x in world.writes(since) if " UID MOVE " in x or " UID COPY " in x]


def folders_of(world, name):
    return [box for _, box, _, _ in world.where(name)["server"]]


def queued():
    with stored.read() as c:
        return [dict(r) for r in c.execute("SELECT kind, state FROM mail_commands ORDER BY id")]


# ── a plan ───────────────────────────────────────────────────────────────────────────────────────

def test_confirms_sent_together_carry_a_plan_out_once(app, world, ai):
    """A double click, or a page sending it again: the one that takes the plan files, and each other hears it has gone."""
    plan = preview(app, ai)
    since = world.mark()
    answers = at_once(lambda: app.post("/api/ai/do-confirm", {"plan": plan["plan"]}))
    assert sorted(r.status for r in answers) == [200] + [410] * (TOGETHER - 1)
    [done] = [r.json for r in answers if r.status == 200]
    assert done["count"] == plan["count"]
    app.settle()
    app.work("commands")                                       # whatever it queued rather than carried out at once
    assert folders_of(world, LUNCH_END) == ["Archive"]
    # Each message the plan named left its inbox once: none was filed twice, and none was left.
    assert len(moved(world, since)) == plan["count"]


def test_a_plan_confirmed_is_gone_for_good(app, world, ai):
    plan = preview(app, ai)
    assert app.post("/api/ai/do-confirm", {"plan": plan["plan"]}).status == 200
    app.settle()
    app.work("commands")
    since = world.mark()
    for _ in range(2):
        assert app.post("/api/ai/do-confirm", {"plan": plan["plan"]}).status == 410
    app.settle()
    app.work("commands")
    assert world.writes(since) == []


@pytest.mark.parametrize("verb, gone, mark", [
    ("archive", 1, None), ("snooze", 1, None), ("star", 0, "\\Flagged"), ("read", 0, "\\Seen")])
def test_a_message_filed_since_the_preview_has_gone_but_for_a_mark_which_follows_it(app, world, ai, verb, gone, mark):
    """The plan names the copies its preview counted. One on its way out by then is the other command's to carry: it is
    told as gone, once, and leaves its inbox once. A mark is set on it where it goes."""
    plan = preview(app, ai, verb)
    world.server.hold("UID MOVE", user=w.ADA)
    since = world.mark()
    archived = app.file("archive", world.copy(LUNCH_END)).json["undo_group"]    # accepted, and its server still at it
    done = app.post("/api/ai/do-confirm", {"plan": plan["plan"]}).json
    assert (done["count"], done["gone"]) == (plan["count"] - gone, gone) and "failed" not in done
    world.server.let_go()
    app.settle()
    app.work("commands")
    assert len(moved(world, since)) == (plan["count"] if verb == "archive" else 1)
    [(_, box, _, flags)] = world.where(LUNCH_END)["server"]
    assert box == "Archive" and (mark is None or mark in flags)
    assert app.undo(archived).status == 200
    assert world.key(LUNCH_END) in keys(app.folder(w.ADA)), "back in the Inbox, not hidden with those the plan snoozed"


def test_a_plan_whose_mail_has_all_gone_says_so_and_changes_nothing(app, world, ai):
    plan = preview(app, ai)
    assert app.file("trash", *app.search(FROM_LIN)).status == 200
    app.settle()
    since = world.mark()
    done = app.post("/api/ai/do-confirm", {"plan": plan["plan"]})
    assert (done.status, done.json["count"], done.json["gone"], done.json["undo_group"]) == (200, 0, plan["count"], None)
    app.settle()
    assert world.writes(since) == []


@pytest.mark.parametrize("verb, change, undone", [
    ("archive", 'UID MOVE {} "Archive"', True), ("trash", 'UID MOVE {} "Trash"', True),
    ("junk", 'UID MOVE {} "Junk"', True), ("read", r"UID STORE {} +FLAGS (\Seen)", False),
    ("unread", r"UID STORE {} -FLAGS (\Seen)", False), ("star", r"UID STORE {} +FLAGS (\Flagged)", False)])
def test_a_plan_does_to_each_message_what_its_verb_says(app, world, ai, verb, change, undone):
    plan, since = preview(app, ai, verb), world.mark()
    uids = [row["uid"] for row in app.search(FROM_LIN)]
    done = app.post("/api/ai/do-confirm", {"plan": plan["plan"]}).json
    app.settle()
    # Moves alike go in one, a mark is one message's.
    each = [",".join(str(uid) for uid in sorted(uids))] if "MOVE" in change else uids
    assert sorted(world.writes(since)) == sorted(f"{w.ADA} [INBOX] {change.format(uid)}" for uid in each)
    assert (done["count"], done["gone"], done["undo_group"] is not None) == (plan["count"], 0, undone)


@pytest.mark.parametrize("preset, wakes", [
    ("tomorrow", "wakes tomorrow 8:00 AM"), ("weekend", "wakes Sat 8:00 AM"), ("next_week", "wakes Nov 9")])
def test_a_plan_that_snoozes_waits_until_its_preset_and_one_undo_takes_it_back(app, ai, preset, wakes):
    plan, conversations = preview(app, ai, "snooze", snooze_preset=preset), {row["thread"] for row in app.search(FROM_LIN)}
    done = app.post("/api/ai/do-confirm", {"plan": plan["plan"]}).json
    assert [row["when"] for row in app.rows("snoozed")] == [wakes] * len(conversations) and done["count"] == plan["count"]
    assert app.undo(done["undo_group"]).status == 200 and app.rows("snoozed") == []


def test_a_restart_ends_every_plan(app, world, ai):
    archive, trash = preview(app, ai), preview(app, ai, "trash")
    app.restart()
    since = world.mark()
    for plan in (archive, trash):
        assert app.post("/api/ai/do-confirm", {"plan": plan["plan"]}).status == 410
    app.settle()
    app.work("commands")
    assert world.writes(since) == [] and queued() == []
    assert folders_of(world, LUNCH_END) == ["INBOX"]


def test_a_plan_made_after_a_restart_is_not_one_made_before_it(app, world, ai):
    """A plan's id is drawn, never counted up from the start, so the id a page kept names no plan of the next run's."""
    before = preview(app, ai)
    app.restart()
    after = preview(app, ai, "trash")
    assert after["plan"] != before["plan"]
    assert app.post("/api/ai/do-confirm", {"plan": before["plan"]}).status == 410
    app.settle()
    app.work("commands")
    assert folders_of(world, LUNCH_END) == ["INBOX"]          # and the plan made since stands, not carried out by it
    assert app.post("/api/ai/do-confirm", {"plan": after["plan"]}).status == 200


# ── a cleanup's token ────────────────────────────────────────────────────────────────────────────

MAILTO = {"List_Unsubscribe": "<mailto:unsubscribe@loom.example.test?subject=unsubscribe%20ada>"}


def archived_issue(world, app):
    """A newer Loom issue offering a way out by mail, in Ada's Archive where a sweep leaves it, opened so its body is
    stored."""
    mid = "<issue-219@loom.example.test>"
    world.deliver(w.ADA, "Archive", w.variant(NEWSLETTER, Message_ID=mid, Date="Mon, 02 Nov 2026 07:00:00 +0000",
                                              Subject="Issue 219: the archived issue", **MAILTO), (w.SEEN,))
    with stored.read() as c:
        pk = c.execute("SELECT pk FROM messages WHERE message_id=?", (mid,)).fetchone()["pk"]
    assert app.get("/api/message/body?" + urlencode(w.copy_of(pk))).status == 200


def token_of(app, addr=LOOM):
    return app.get(f"/api/cleanup/sender?addr={addr}").json["confirm_token"]


def execute(app, token, addr=LOOM):
    return app.post("/api/cleanup/execute", {"from_addr": addr, "do_unsubscribe": True, "confirm_token": token})


def unsubscribes(app):
    """The unsubscribe mail the outbox holds, by who each goes to."""
    return [i["to"] for i in app.get("/api/outbox").json["items"]]


def test_a_token_sent_together_unsubscribes_once(app, world):
    archived_issue(world, app)
    token = token_of(app)
    answers = at_once(lambda: execute(app, token))
    assert all(r.status == 200 and r.json["ok"] for r in answers), [r.json for r in answers]
    assert unsubscribes(app) == [["unsubscribe@loom.example.test"]]


def test_a_token_replayed_unsubscribes_once(app, world):
    archived_issue(world, app)
    token = token_of(app)
    assert execute(app, token).json["status"] == "mailto_sent"
    for _ in range(2):
        assert execute(app, token).json["ok"]
    assert unsubscribes(app) == [["unsubscribe@loom.example.test"]]


def test_a_token_from_before_a_restart_sends_nothing(app, world):
    """It's signed with a secret each run draws afresh."""
    archived_issue(world, app)
    token = token_of(app)
    app.restart()
    r = execute(app, token).json
    assert (r["ok"], r["status"]) == (True, "no_token")
    assert unsubscribes(app) == [] and world.smtp.messages == []
    # The same request with the token this run made goes: it was the token, and nothing else, that stopped it.
    assert execute(app, token_of(app)).json["status"] == "mailto_sent"
    assert unsubscribes(app) == [["unsubscribe@loom.example.test"]]


def test_each_run_signs_a_token_of_its_own(app, world):
    archived_issue(world, app)
    before = token_of(app)
    app.restart()
    after = token_of(app)
    assert before.partition(".")[0] == after.partition(".")[0]     # the same frozen time, so only the secret differs
    assert before != after
