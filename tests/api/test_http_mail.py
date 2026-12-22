"""The mail actions, over HTTP against the fake server: seen, flag, archive, junk, trash, whole
conversations, and Undo. Each step pins the answer, the IMAP commands that changed mail on the
server, and where the message is afterwards, on the server and in the database. The golden
files are in tests/golden/http_mail/.

Each provider files mail its own way. Ada's plain IMAP host moves the message. Bea's Proton Bridge
moves it, and marks anything copied into Trash as read. Cy's Gmail drops a label instead.
"""
import re

import pytest

import stored
from contract import NOWHERE
from event_stream import Stream
from fixtures import world as w

BAD_KEY = {**NOWHERE, "key": "x"}


def conversation(copy):
    """A conversation Ada doesn't have, named by `copy`."""
    return {"copy": copy, "conversation": {"account": w.ADA, "thread_id": "gone"}}


@pytest.fixture
def act(app, golden, world):
    """`act(label, ask, *names)`: what `ask` asks of the app, then on the record its answer, the server writes it caused
    and where each of the corpus messages `names` is once its try, which runs after the answer, has ended."""
    def acted(label, ask, *names):
        since = world.mark()
        r = golden.record(label, ask())
        if "undo_group" in r.json:                 # the server draws its name
            golden.alias(r.json["undo_group"], "<undo group>")
        app.settle()
        golden.note(f"{label}: server writes", world.writes(since))
        for name in names:
            golden.note(f"{label}: where {name} is", world.where(name))
    return acted


@pytest.fixture
def undo(app, act):
    """`undo(label, *names)`: the last thing done taken back, as `act` records it."""
    return lambda label, *names: act(f"undo {label}", app.undo, *names)


# ── flags ────────────────────────────────────────────────────────────────

def test_seen_and_flagged(app, world, act):
    unread = "ada-inbox-02-lunch-confirm.eml"
    copy = world.copy(unread)
    act("mark read", lambda: app.flag("seen", copy), unread)
    act("mark unread", lambda: app.flag("seen", copy, on=False), unread)
    act("star", lambda: app.flag("flagged", copy), unread)
    act("unstar", lambda: app.flag("flagged", copy, on=False), unread)
    act("flag seen", lambda: app.flag("seen", copy), unread)
    act("flag deleted", lambda: app.flag("deleted", copy), unread)
    act("flag answered", lambda: app.flag("answered", copy), unread)
    act("flag a bad key", lambda: app.flag("flagged", BAD_KEY))
    act("flag a missing message", lambda: app.flag("seen", NOWHERE))
    act("undo with nothing to undo", app.undo)


def test_a_refused_flag_change_leaves_the_local_row_alone_and_is_told(app, world):
    name = "ada-inbox-02-lunch-confirm.eml"
    s = Stream(app)
    s.frame()
    world.server.fail("UID STORE")
    assert app.flag("seen", world.copy(name)).status == 200
    app.settle()                                           # its try, which the server refuses
    # The mark was answered as taken: this event is what tells whoever made it that it wasn't.
    assert s.event().split("\n")[1:] == ["event: commands-changed",
                                         'data: {"given_back": {"op": "flag", "why": "refused"}}']
    s.close()
    assert world.row(name)["seen"] == 0
    assert [(i["op"], i["state"], i["error"]) for i in app.get("/api/pending").json["items"]] == [
        ("flag", "error", "refused")]


def test_a_message_opened_is_read_and_where_its_server_wont_have_it_nothing_is_said(app, world):
    """Nobody asked for the mark a reader makes by itself: refused, as in a folder a person may only read, it is unread
    again, and the clients hear only that mail changed. No toast, and nothing in the tray a message opened."""
    name = "ada-inbox-02-lunch-confirm.eml"
    assert app.command("opened", world.whole(name)).json["count"] == 1
    app.settle()
    assert r"\Seen" in world.where(name)["server"][0][3] and world.row(name)["seen"] == 1
    assert app.flag("seen", world.copy(name), on=False).status == 200
    app.settle()
    s = Stream(app)
    s.frame()
    world.server.fail("UID STORE")
    assert app.command("opened", world.copy(name)).status == 200
    app.settle()
    assert s.event().split("\n")[1:] == ["event: commands-changed", "data: {}"]
    s.close()
    assert world.row(name)["seen"] == 0
    assert app.get("/api/pending").json["items"] == []


# ── archive, junk, trash, and their undo ─────────────────────────────

def test_archive_on_each_provider_and_undo(app, world, act, undo):
    for name in ("ada-inbox-05-receipt.eml", "bea-inbox-01-client.eml", "cy-inbox-03-unrelated.eml"):
        act(f"archive {name}", lambda: app.file("archive", world.copy(name)), name)
    for name in ("cy-inbox-03-unrelated.eml", "bea-inbox-01-client.eml", "ada-inbox-05-receipt.eml"):
        undo(name, name)
    undo("once more than there is")


def test_junk_on_each_provider_and_undo(app, world, act, undo):
    for name in ("ada-inbox-12-scam.eml", "bea-inbox-02-security.eml", "cy-inbox-02-thread-end.eml"):
        act(f"junk {name}", lambda: app.file("junk", world.copy(name)), name)
    for name in ("cy-inbox-02-thread-end.eml", "bea-inbox-02-security.eml", "ada-inbox-12-scam.eml"):
        undo(name, name)


def test_trash_on_each_provider_and_undo(app, world, act, undo):
    # Bea's message is unread: Proton marks what lands in Trash as read, and Undo must not
    # bring it back read.
    for name in ("ada-inbox-09-rfc2047-folded.eml", "bea-inbox-01-client.eml", "cy-inbox-03-unrelated.eml"):
        act(f"trash {name}", lambda: app.file("trash", world.copy(name)), name)
    for name in ("cy-inbox-03-unrelated.eml", "bea-inbox-01-client.eml", "ada-inbox-09-rfc2047-folded.eml"):
        undo(name, name)
    act("trash without a key", lambda: app.file("trash"))
    act("trash a missing message", lambda: app.file("trash", NOWHERE))


def test_undoing_a_proton_trash_brings_unread_mail_back_unread(app, world):
    name = "bea-inbox-01-client.eml"                       # unread in Bea's INBOX
    assert app.file("trash", world.copy(name)).status == 200
    app.settle()
    assert app.undo().status == 200
    where = world.where(name)
    assert [(box, flags) for _, box, _, flags in where["server"]] == [("INBOX", [])]
    assert [r["seen"] for r in where["db"]] == [0]


def test_undoing_a_proton_trash_of_read_mail_leaves_it_read(app, world):
    name = "bea-inbox-02-security.eml"                     # read in Bea's INBOX
    assert app.file("trash", world.copy(name)).status == 200
    app.settle()
    assert app.undo().status == 200
    where = world.where(name)
    assert [(box, flags) for _, box, _, flags in where["server"]] == [("INBOX", ["\\Seen"])]
    assert [r["seen"] for r in where["db"]] == [1]


def test_trash_and_undo_elsewhere_neither_read_nor_change_seen(app, world):
    name = "ada-inbox-01-lunch.eml"                        # on a server that leaves flags alone
    copy, since = world.copy(name), world.mark()
    assert app.file("trash", copy).status == 200
    app.settle()
    [(_, _, trashed, _)] = world.where(name)["server"]
    assert app.undo().status == 200
    sent = [c["line"].split(" ", 1)[1] for c in world.server.commands[since:]]
    # No STORE: a kept connection's ENABLE CONDSTORE, sent as it opened, is none. The flags read are of the copy each
    # moves: the trash's before it moves, for whether \Deleted rides along to where COPYUID says it landed, and the
    # Undo's of the one it left in Trash, for whether it is there still. No \Seen is read to be put back, as on Proton.
    assert not [line for line in sent if re.search(r"\bSTORE\b", line.upper())]
    assert [line for line in sent if line.upper().endswith(" (FLAGS)")] == [
        f"UID FETCH {copy['uid']} (FLAGS)", f"UID FETCH {trashed} (FLAGS)"]


def test_the_rows_of_one_command_undo_together(app, world, act, undo):
    names = ("ada-inbox-05-receipt.eml", "ada-inbox-09-rfc2047-folded.eml")
    act("archive two", lambda: app.file("archive", *map(world.copy, names)), *names)
    undo("the two", *names)


# ── when the server refuses or can't be reached ─────────────────────────────

def test_a_refused_move_keeps_the_message(app, world, act):
    name = "ada-inbox-05-receipt.eml"
    world.server.fail("UID MOVE")
    world.server.fail("UID COPY")
    act("archive refused by the server", lambda: app.file("archive", world.copy(name)), name)


def test_a_server_without_move_gets_copy_store_expunge(app, world, act, undo):
    name = "ada-inbox-05-receipt.eml"
    world.server.fail("UID MOVE", "BAD [CANNOT] MOVE not supported")
    act("archive by COPY", lambda: app.file("archive", world.copy(name)), name)
    undo("the copied archive", name)


def test_an_unreachable_server_queues_the_move(app, golden, world, act):
    name = "ada-inbox-05-receipt.eml"
    world.server.drop("SELECT", user=w.ADA)
    act("archive while the server drops us", lambda: app.file("archive", world.copy(name)), name)
    golden.note("queued mutations", stored.q(
        "SELECT account, kind, message_id, src_folder, dest, applied FROM mail_commands ORDER BY id"))


# ── whole conversations ────────────────────────────────────────────────

def test_archive_and_trash_a_whole_conversation(app, world, act, undo):
    lunch = ("ada-inbox-01-lunch.eml", "ada-inbox-02-lunch-confirm.eml", "ada-sent-01-lunch-reply.eml")
    act("archive the lunch conversation", lambda: app.file("archive", world.whole(lunch[1])), *lunch)
    undo("the lunch conversation", *lunch)
    venue = ("cy-inbox-01-thread-start.eml", "cy-inbox-02-thread-end.eml", "cy-sent-01-thread-reply.eml")
    act("trash the venue conversation", lambda: app.file("trash", world.whole(venue[1])), *venue)
    undo("the venue conversation", *venue)
    act("archive a conversation of a missing message", lambda: app.file("archive", conversation(NOWHERE)))
    act("archive a conversation with a bad key", lambda: app.file("archive", conversation(BAD_KEY)))
