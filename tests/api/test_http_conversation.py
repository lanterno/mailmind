"""A conversation open in the reader as its mail changes (#90): read again by its thread and a message of it
(`/api/thread`), it is still answered once arriving mail joined it to another, under the id it has now; and in a list
of conversations a tab holds the row of the one being read, whichever of its messages that row shows by then, where
the reader names it (`keep`'s `account` and `thread`)."""
from urllib.parse import urlencode

import pytest

from fixtures import world as w
import stored as store

INBOX = {"list": "folder", "account": w.ADA, "folder": "INBOX", "grouped": True, "first": 0, "count": 50}


def arrives(app, world, subject, mid, *answers, at="Mon, 02 Nov 2026 11:00:00 +0000", seen=False):
    """A message in Ada's Inbox, synced, that answers those of `answers`: its row in the store."""
    refs = " ".join(f"<{a}@example.test>" for a in answers)
    world.server.deliver(w.ADA, "INBOX", (
        f"From: Someone <someone@example.test>\r\nTo: Ada <ada@example.test>\r\nSubject: {subject}\r\n"
        f"Message-ID: <{mid}@example.test>\r\n" + (f"References: {refs}\r\n" if refs else "")
        + f"Date: {at}\r\n\r\nWhich blue?\r\n").encode(), flags=("\\Seen",) if seen else ())
    app.work("sync", w.ADA, "INBOX")
    [row] = store.q("SELECT message_key AS key, folder, uid, thread_id FROM messages WHERE message_id=?", f"<{mid}@example.test>")
    return row


def thread(app, thread_id, **more):
    r = app.get("/api/thread?" + urlencode({"account": w.ADA, "thread_id": thread_id, **more}))
    assert r.status == 200, r.json
    return r.json


def joined(app, world):
    """Two conversations of one message each, then a message that answers both: the one whose id went, and the one that
    goes on."""
    one, other = (arrives(app, world, s, s.lower(), at=f"Mon, 02 Nov 2026 1{i}:00:00 +0000") for i, s in enumerate(("Cloth", "Thread")))
    assert one["thread_id"] != other["thread_id"]
    both = arrives(app, world, "Re: Cloth", "both", "cloth", "thread", at="Mon, 02 Nov 2026 12:00:00 +0000")
    return (one, other) if both["thread_id"] == other["thread_id"] else (other, one)


def test_a_conversation_joined_to_another_is_answered_under_the_id_it_has_now(app, world):
    went, stays = joined(app, world)
    assert thread(app, went["thread_id"])["items"] == []                    # nothing is left under the id asked
    now = thread(app, went["thread_id"], key=went["key"])
    assert now == thread(app, stays["thread_id"])
    assert now["thread_id"] == stays["thread_id"] and now["count"] == 3


def test_a_conversation_still_under_its_id_is_the_one_answered_whatever_message_is_named(app, world):
    one, other = (arrives(app, world, s, s.lower()) for s in ("Cloth", "Thread"))
    assert thread(app, one["thread_id"], key=other["key"]) == thread(app, one["thread_id"])


def test_a_conversation_with_nothing_left_and_no_message_of_it_here_is_empty(app, world):
    gone = thread(app, "no-such-thread", key=10**9)
    assert gone["items"] == [] and gone["thread_id"] == "no-such-thread" and gone["reply_key"] is None


def test_a_key_that_is_no_number_is_a_bad_request(app):
    assert app.get(f"/api/thread?account={w.ADA}&thread_id=t&key=lunch").status == 400


def copy(row):
    return {k: row[k] for k in ("key", "folder", "uid")}


def open_as_one(row):
    """The copy open in the reader, in the conversation it is read in."""
    return {**copy(row), "account": w.ADA, "thread": row["thread_id"]}


def held(app, only, keep=None):
    r = app.post("/api/view/open", {**INBOX, "only": only, **({"keep": keep} if keep else {})})
    assert r.status == 200, r.json
    return r.json


def hears(app, view, keep=None):
    r = app.post("/api/view/changed", {"view": view["view"], **({"keep": keep} if keep else {})})
    assert r.status == 200, r.json
    return r.json


def shown(answer):
    return [row for part in answer["batch"]["ranges"] for row in part["rows"]]


@pytest.mark.parametrize("only", ["unread", "needs_you"])
def test_a_tab_holds_the_conversation_being_read_by_whichever_message_its_row_shows(app, world, only):
    first = arrives(app, world, "Cloth", "cloth", seen=True)
    read = arrives(app, world, "Re: Cloth", "second", "cloth", at="Mon, 02 Nov 2026 11:30:00 +0000", seen=True)
    view = held(app, only, keep=open_as_one(read))
    assert [r["count"] for r in shown(view) if r["thread"] == read["thread_id"]] == [2]
    later = arrives(app, world, "Re: Cloth", "later", "cloth", at="Mon, 02 Nov 2026 12:00:00 +0000", seen=True)
    said = hears(app, view, keep=open_as_one(read))                         # the reader still names the message it opened
    assert [(r["key"], r["count"]) for r in shown(said) if r["thread"] == read["thread_id"]] == [(later["key"], 3)]
    assert said["counts"][only] == view["counts"][only]                     # held, and counted as the tab counts it
    for gone in (later, read):                                              # its latest filed, and the one the reader names
        assert app.post("/api/archive", copy(gone)).status == 200
        app.work("commands")
    said = hears(app, view, keep=open_as_one(read))
    assert [(r["key"], r["count"]) for r in shown(said) if r["thread"] == read["thread_id"]] == [(first["key"], 1)]
    closed = hears(app, view)                                               # the reader closed: it no longer fits
    assert closed["batch"]["total"] == said["batch"]["total"] - 1


def test_a_tab_holds_the_conversation_being_read_as_mail_joins_it_to_another(app, world):
    one, other = (arrives(app, world, s, s.lower(), at=f"Mon, 02 Nov 2026 1{i}:00:00 +0000", seen=True)
                  for i, s in enumerate(("Cloth", "Thread")))
    views = [(row, held(app, "unread", keep=open_as_one(row))) for row in (one, other)]
    both = arrives(app, world, "Re: Cloth", "both", "cloth", "thread", at="Mon, 02 Nov 2026 12:00:00 +0000", seen=True)
    for row, view in views:                                                 # whichever id went, by the copy it opened
        said = hears(app, view, keep=open_as_one(row))
        assert [(r["key"], r["count"]) for r in shown(said) if r["thread"] == both["thread_id"]] == [(both["key"], 3)]


def test_a_tab_holds_a_message_open_alone_by_its_own_row_only(app, world):
    """The page leaves it as it is when its conversation grows, so a row of the conversation's would be one nobody chose."""
    read = arrives(app, world, "Cloth", "cloth", seen=True)
    view = held(app, "unread", keep=copy(read))
    assert read["key"] in [r["key"] for r in shown(view)]
    later = arrives(app, world, "Re: Cloth", "later", "cloth", at="Mon, 02 Nov 2026 12:00:00 +0000", seen=True)
    said = hears(app, view, keep=copy(read))
    assert later["key"] not in [r["key"] for r in shown(said)] and said["batch"]["total"] == view["total"] - 1


@pytest.mark.parametrize("half", [{"account": w.ADA}, {"thread": "t1"}, {"account": w.ADA, "thread": 7}])
def test_a_conversation_named_by_half_is_a_bad_request(app, half):
    keep = {"key": 1, "folder": "INBOX", "uid": 1, **half}
    assert app.post("/api/view/open", {**INBOX, "only": "unread", "keep": keep}).status == 400


def test_a_list_of_messages_holds_the_copy_open_alone(app, world):
    read = arrives(app, world, "Cloth", "cloth", seen=True)
    later = arrives(app, world, "Re: Cloth", "later", "cloth", at="Mon, 02 Nov 2026 12:00:00 +0000", seen=True)
    r = app.post("/api/view/open", {**INBOX, "grouped": False, "only": "unread", "keep": open_as_one(read)}).json
    keys = [row["key"] for row in shown(r)]
    assert read["key"] in keys and later["key"] not in keys
