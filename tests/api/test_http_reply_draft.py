"""Reply on a message that already has a reply saved to it opens that reply, with its words, never a second, empty one.

The message as it opens (`/api/message/body`) names the newest draft that answers it (`reply_draft`): MailMind's own by its
id, wherever its newest save is, and another app's by its copy in Drafts, with how many more answer it. `/api/draft/resume`
opens either. A save kept on this Mac opens from the journal; one that has reached Drafts opens from its copy there, listed
as it was filed, or first if it isn't, as where no list had opened Drafts by then. A send or a discard leaves the message with no reply
waiting, and so does a copy another app deleted.
"""
from datetime import timedelta
from urllib.parse import urlencode

import pytest

from fixtures import world as w

LUNCH = "ada-inbox-01-lunch.eml"
CONTRACT = "bea-inbox-01-client.eml"          # Bea's Apple Mail draft in Drafts answers it


def reply(world, **kw):
    return {"account": w.ADA, "mode": "reply", "original_key": world.key(LUNCH), "to": ["lin@example.test"],
            "subject": "Re: Lunch on Thursday?", "text": "Thursday suits me.", "idempotency_key": "box-1", **kw}


def save(app, body):
    r = app.post("/api/draft", body)
    assert r.status == 200 and r.json["ok"], r.json
    return r.json


def waiting(app, world, name=LUNCH):
    """What the message says, as it opens, of a reply saved to it: None for none."""
    r = app.get("/api/message/body?" + urlencode(world.copy(name)))
    assert r.status == 200, r.json
    return r.json.get("reply_draft")


def reopen(app, found):
    """The draft a message names, opened as a client opens it: MailMind's own by its id, another app's by its copy."""
    return app.post("/api/draft/resume", {"draft_id": found["draft_id"]} if found["draft_id"] else found["in_drafts"])


def drafts_on_the_server(world, account=w.ADA):
    with world.server.lock:
        box = world.server.mailbox(account, "Drafts")
        return {uid: m for uid, m in box.messages.items() if "\\Deleted" not in m.flags and b"Thursday suits" in m.raw}


def listed_in_drafts():
    """The copies of the reply the database lists in Ada's Drafts."""
    import stored as store
    c = store.conn()
    try:
        return c.execute("SELECT count(*) FROM messages WHERE account=? AND folder='Drafts' AND subject=?",
                         (w.ADA, "Re: Lunch on Thursday?")).fetchone()[0]
    finally:
        c.close()


def never_opened(app, account, folder):
    """The folder as one no list has opened: nothing of it is stored, and no scan of it has begun. Written while the server
    is stopped."""
    import stored as store
    with app.stopped():
        c = store.conn()
        try:
            c.execute("DELETE FROM sync_state WHERE account=? AND folder=?", (account, folder))
            c.execute("DELETE FROM messages WHERE account=? AND folder=?", (account, folder))
            c.commit()
        finally:
            c.close()


def test_a_message_no_draft_answers_names_none(app, world):
    assert waiting(app, world) is None


def test_a_reply_kept_on_this_mac_opens_from_the_journal(app, world):
    did = save(app, reply(world, autosave=True))["draft_id"]
    assert drafts_on_the_server(world) == {}
    found = waiting(app, world)
    assert found == {"draft_id": did, "in_drafts": None, "more": 0}
    r = reopen(app, found)
    assert r.status == 200, r.json
    assert (r.json["draft_id"], r.json["mode"], r.json["text"].startswith("Thursday suits me.")) == (did, "reply", True)
    assert r.json["original_key"] == world.key(LUNCH)


def test_a_reply_kept_here_read_only_opens_after_a_restart(app, world):
    app.env["MAILMIND_PROFILE"] = "read-only"
    app.restart()
    saved = save(app, reply(world))
    assert saved["pushed"] is False
    app.restart()
    found = waiting(app, world)
    assert found == {"draft_id": saved["draft_id"], "in_drafts": None, "more": 0}
    r = reopen(app, found)
    assert r.status == 200 and r.json["text"].startswith("Thursday suits me."), r.json
    assert drafts_on_the_server(world) == {}


def test_a_reply_that_reached_drafts_opens_after_a_restart_though_drafts_was_never_opened(app, world):
    never_opened(app, w.ADA, "Drafts")
    saved = save(app, reply(world))
    assert saved["pushed"] is True and len(drafts_on_the_server(world)) == 1
    app.restart()
    found = waiting(app, world)
    assert found == {"draft_id": saved["draft_id"], "in_drafts": None, "more": 0}
    assert listed_in_drafts() == 0
    r = reopen(app, found)
    assert r.status == 200, r.json
    assert (r.json["draft_id"], r.json["text"].startswith("Thursday suits me.")) == (saved["draft_id"], True)
    # It opened from its copy, which Drafts now lists, and the copy stays the one draft.
    assert listed_in_drafts() == 1 and len(drafts_on_the_server(world)) == 1
    assert waiting(app, world) == found


def test_a_reply_listed_in_drafts_opens_from_its_copy(app, world):
    saved = save(app, reply(world))
    assert listed_in_drafts() == 1                     # as it was filed, with no sync of Drafts
    found = waiting(app, world)
    assert found == {"draft_id": saved["draft_id"], "in_drafts": None, "more": 0}
    r = reopen(app, found)
    assert r.status == 200, r.json
    assert r.json["text"].startswith("Thursday suits me.")


def test_a_reply_saved_again_opens_with_its_newest_words(app, world):
    first = save(app, reply(world))
    app.clock.shift(timedelta(minutes=2))
    save(app, reply(world, draft_id=first["draft_id"], base_version=first["version"], text="Friday, then.", autosave=True))
    found = waiting(app, world)
    assert found == {"draft_id": first["draft_id"], "in_drafts": None, "more": 0}
    assert reopen(app, found).json["text"].startswith("Friday, then.")


def test_another_apps_reply_in_drafts_is_named_by_its_copy(app, world):
    found = waiting(app, world, CONTRACT)
    assert found == {"draft_id": None, "in_drafts": world.copy("bea-drafts-01-apple-mail.eml"), "more": 0}
    r = reopen(app, found)
    assert r.status == 200, r.json
    assert r.json["mode"] == "reply" and r.json["original_key"] == world.key(CONTRACT)


def test_of_two_replies_the_newest_opens_and_the_other_is_counted(app, world):
    older = save(app, reply(world, autosave=True))["draft_id"]
    app.clock.shift(timedelta(minutes=5))
    newer = save(app, reply(world, idempotency_key="box-2", text="Or Friday?", autosave=True))["draft_id"]
    assert older != newer
    assert waiting(app, world) == {"draft_id": newer, "in_drafts": None, "more": 1}


def test_a_reply_sent_leaves_none_waiting(app, world):
    saved = save(app, reply(world))
    r = app.post("/api/send", reply(world, draft_id=saved["draft_id"], idempotency_key="send-1"))
    assert r.status == 200 and r.json["ok"], r.json
    assert waiting(app, world) is None                 # queued: the send holds it
    app.clock.shift(timedelta(seconds=r.json["undo_seconds"] + 1))
    app.work("outbox")
    assert drafts_on_the_server(world) == {}
    assert waiting(app, world) is None


def test_a_reply_discarded_leaves_none_waiting(app, world):
    kept = save(app, reply(world, autosave=True))["draft_id"]
    pushed = save(app, reply(world, idempotency_key="box-2", text="Or Friday?"))["draft_id"]
    for did in (kept, pushed):
        assert app.post("/api/draft", {"delete": True, "draft_id": did}).json["ok"]
    assert waiting(app, world) is None
    app.work("drafts")
    assert drafts_on_the_server(world) == {} and waiting(app, world) is None


def test_a_reply_whose_copy_another_app_deleted_answers_nothing_any_more(app, world):
    saved = save(app, reply(world))
    with world.server.lock:
        world.server.mailbox(w.ADA, "Drafts").messages.clear()
    found = waiting(app, world)
    assert found == {"draft_id": saved["draft_id"], "in_drafts": None, "more": 0}
    r = reopen(app, found)
    assert r.status == 404 and r.json["detail"] == "That draft is no longer in Drafts."
    assert waiting(app, world) is None


def other_app_renumbers(world):
    """Ada's server numbers her Drafts afresh, as one rebuilt does: its UIDs now name other messages."""
    world.server.renumber(w.ADA, "Drafts", first=20)


def other_app_saves_it_again(world):
    """Another app replaces the copy, under its own Message-ID, as Thunderbird saves a draft again."""
    with world.server.lock:
        box = world.server.mailbox(w.ADA, "Drafts")
        [(uid, copy)] = [(uid, m) for uid, m in box.messages.items() if b"Thursday suits" in m.raw]
        raw = copy.raw
        del box.messages[uid]
    world.server.deliver(w.ADA, "Drafts", raw, flags=("\\Seen", "\\Draft"))


@pytest.mark.parametrize("moved", [other_app_renumbers, other_app_saves_it_again])
def test_a_reply_whose_copy_has_another_number_now_still_opens(app, world, moved):
    saved = save(app, reply(world))
    moved(world)
    found = waiting(app, world)
    r = reopen(app, found)
    assert r.status == 200, r.json
    assert (r.json["draft_id"], r.json["text"].startswith("Thursday suits me.")) == (saved["draft_id"], True)
    assert waiting(app, world) == found                 # and the message still names it, once


def test_a_reply_whose_folder_cant_be_read_again_is_still_the_messages(app, world):
    save(app, reply(world))
    other_app_renumbers(world)
    found = waiting(app, world)
    world.server.fail("UID SEARCH", user=w.ADA, times=None, when=lambda args: "Message-ID" not in str(args) and "UID" not in str(args))
    r = reopen(app, found)
    world.server.clear_faults()
    assert r.status != 404, r.json
    assert waiting(app, world) == found
    assert reopen(app, found).status == 200


def test_a_reply_on_gmail_opens_though_all_mail_holds_it_too(app, world):
    """Gmail lists the draft in All Mail under the same Message-ID, read later than its copy in Drafts."""
    app.get("/api/messages?" + urlencode({"account": w.CY, "folder": "[Gmail]/Drafts"}))
    original = world.key("cy-inbox-03-unrelated.eml")
    saved = save(app, {"account": w.CY, "mode": "reply", "original_key": original, "to": ["lin@example.test"],
                       "subject": "Re: that", "text": "Thursday suits me.", "idempotency_key": "box-gmail"})
    with world.server.lock:
        [copy] = [m.raw for m in world.server.mailbox(w.CY, "[Gmail]/Drafts").messages.values() if b"Thursday suits" in m.raw]
        held = any(b"Thursday suits" in m.raw for m in world.server.mailbox(w.CY, "[Gmail]/All Mail").messages.values())
    if not held:
        world.server.deliver(w.CY, "[Gmail]/All Mail", copy, flags=("\\Seen", "\\Draft"))
    app.work("sync", w.CY, "[Gmail]/All Mail")
    r = app.post("/api/draft/resume", {"draft_id": saved["draft_id"]})
    assert r.status == 200 and r.json["text"].startswith("Thursday suits me."), r.json


def test_a_connection_lost_as_a_draft_is_looked_for_says_so(app, world):
    save(app, reply(world))
    other_app_renumbers(world)
    found = waiting(app, world)
    world.server.drop("UID SEARCH", user=w.ADA, times=None, when=lambda args: "Message-ID" not in str(args) and "UID" not in str(args))
    r = reopen(app, found)
    world.server.clear_faults()
    assert r.status == 502 and r.json["type"] == "/problems/unreachable", r.json
    assert reopen(app, found).status == 200
