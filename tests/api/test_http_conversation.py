"""A conversation open in the reader as its mail changes (#90): read again by its thread and a message of it
(`/api/thread`), it is still answered once arriving mail joined it to another, under its new id; and in a list of
conversations a tab holds the row of the one being read, whichever of its messages that row shows by then, where the
reader names it (`keep`, with its conversation)."""
from urllib.parse import urlencode

import pytest

from contract import HeldList, keys, whole
from fixtures import world as w

INBOX = {"account": w.ADA, "folder": "INBOX", "grouped": True}


def arrives(app, world, subject, mid, *answers, at="11:00", seen=False):
    """A message in Ada's Inbox, synced, that answers those of `answers`: its row there."""
    refs = " ".join(f"<{a}@example.test>" for a in answers)
    uid = world.deliver(w.ADA, "INBOX", (
        f"From: Someone <someone@example.test>\r\nTo: Ada <ada@example.test>\r\nSubject: {subject}\r\n"
        f"Message-ID: <{mid}@example.test>\r\n" + (f"References: {refs}\r\n" if refs else "")
        + f"Date: Mon, 02 Nov 2026 {at}:00 +0000\r\n\r\nWhich blue?\r\n").encode(), flags=("\\Seen",) if seen else ())
    return app.row(w.ADA, "INBOX", uid=uid).json


def cloth_and_thread(app, world, seen=False):
    """Two conversations of one message each, "Cloth" the older."""
    return (arrives(app, world, "Cloth", "cloth", at="10:00", seen=seen),
            arrives(app, world, "Thread", "thread", at="11:00", seen=seen))


def thread(app, thread_id, **more):
    r = app.get("/api/thread?" + urlencode({"account": w.ADA, "thread_id": thread_id, **more}))
    assert r.status == 200, r.json
    return r.json


def test_a_conversation_joined_to_another_is_answered_under_its_new_id(app, world):
    one, other = cloth_and_thread(app, world)
    assert one["thread"] != other["thread"]
    both = arrives(app, world, "Re: Cloth", "both", "cloth", "thread", at="12:00")
    went, stays = (one, other) if both["thread"] == other["thread"] else (other, one)
    assert thread(app, went["thread"])["items"] == []                       # nothing is left under the id asked
    joined = thread(app, went["thread"], key=went["key"])
    assert joined == thread(app, stays["thread"])
    assert joined["thread_id"] == stays["thread"] and joined["count"] == 3


def test_a_conversation_still_under_its_id_is_the_one_answered_whatever_message_is_named(app, world):
    one, other = cloth_and_thread(app, world)
    assert thread(app, one["thread"], key=other["key"]) == thread(app, one["thread"])


def test_a_conversation_with_nothing_left_and_no_message_of_it_here_is_empty(app):
    gone = thread(app, "no-such-thread", key=10**9)
    assert gone["items"] == [] and gone["thread_id"] == "no-such-thread" and gone["reply_key"] is None


def test_a_key_that_is_no_number_is_a_bad_request(app):
    assert app.get(f"/api/thread?account={w.ADA}&thread_id=t&key=lunch").status == 400


def shows(held, row):
    """The rows the list holds of the conversation `row` is in: each by the message it shows, and how many it counts."""
    return [(r["key"], r["count"]) for r in held.rows if r["thread"] == row["thread"]]


@pytest.mark.parametrize("only", ["unread", "needs_you"])
def test_a_tab_holds_the_conversation_being_read_by_whichever_message_its_row_shows(app, world, only):
    first = arrives(app, world, "Cloth", "cloth", seen=True)
    read = arrives(app, world, "Re: Cloth", "second", "cloth", at="11:30", seen=True)
    held = HeldList(app, "folder", **INBOX, only=only, keep=whole(read))
    fitting, conversations = held.counts[only], held.total
    assert shows(held, read) == [(read["key"], 2)] and conversations == fitting + 1
    later = arrives(app, world, "Re: Cloth", "later", "cloth", at="12:00", seen=True)
    held.hear(whole(read))                                                # the reader still names the message it opened
    assert shows(held, read) == [(later["key"], 3)] and held.counts[only] == fitting
    for gone in (later, read):                                              # its latest, and the one the reader names
        assert app.file("archive", gone).status == 200
        app.settle()
    held.hear(whole(read))
    assert shows(held, read) == [(first["key"], 1)] and held.total == conversations
    held.hear()                                                             # the reader closed: it no longer fits
    assert shows(held, read) == [] and held.total == fitting


def test_a_tab_holds_the_conversation_being_read_as_mail_joins_it_to_another(app, world):
    tabs = [(row, HeldList(app, "folder", **INBOX, only="unread", keep=whole(row)))
            for row in cloth_and_thread(app, world, seen=True)]
    both = arrives(app, world, "Re: Cloth", "both", "cloth", "thread", at="12:00", seen=True)
    for row, held in tabs:                                                  # whichever id went, by the copy it opened
        held.hear(whole(row))
        assert shows(held, both) == [(both["key"], 3)]


def test_a_tab_holds_a_message_open_alone_by_its_own_row_only(app, world):
    """The page leaves it as it is when its conversation grows, so the conversation's row would be one nobody chose."""
    read = arrives(app, world, "Cloth", "cloth", seen=True)
    held = HeldList(app, "folder", **INBOX, only="unread", keep=read)
    before = held.total
    assert shows(held, read) == [(read["key"], 1)]
    arrives(app, world, "Re: Cloth", "later", "cloth", at="12:00", seen=True)
    held.hear(read)
    assert shows(held, read) == [] and held.total == before - 1


def test_a_list_of_messages_holds_the_copy_open_alone(app, world):
    read = arrives(app, world, "Cloth", "cloth", seen=True)
    later = arrives(app, world, "Re: Cloth", "later", "cloth", at="12:00", seen=True)
    held = HeldList(app, "folder", account=w.ADA, folder="INBOX", only="unread", keep=whole(read))
    assert read["key"] in keys(held.rows) and later["key"] not in keys(held.rows)
