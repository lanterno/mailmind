"""A mark is of its message wherever that goes, over HTTP: what docs/writes-and-undo.md says of it
(`MailCommands::aim_marks`). One asked of a message on its way out follows it to where it goes, and one asked while no
one knows where a move left its message, since its server went silent, waits until that is known, or until an Undo or a
Discard takes the move back."""
from datetime import timedelta

import pytest

import stored as store
from contract import copy_of, whole
from fixtures import world as w

RECEIPT = "ada-inbox-05-receipt.eml"
LUNCH = "ada-inbox-01-lunch.eml"
CONFIRM = "ada-inbox-02-lunch-confirm.eml"          # the latest of one conversation with it


def on_server(world, name):
    """Where the message is on its server, and whether it is starred there."""
    return [(box, r"\Flagged" in flags) for _, box, _, flags in world.where(name)["server"]]


def test_a_star_asked_of_a_message_being_filed_lands_where_it_went(app, world):
    copy = world.copy(RECEIPT)
    world.server.hold("UID MOVE", user=w.ADA)
    assert app.file("archive", copy).status == 200
    assert world.server.held(), "its server is at the move"
    try:
        starred = app.flag("flagged", copy)          # named as the reader still shows it
        assert (starred.status, starred.json["count"]) == (200, 1)
    finally:
        world.server.let_go()
    app.settle()
    assert on_server(world, RECEIPT) == [("Archive", True)]
    world.sync(w.ADA, "Archive")
    assert [row["flagged"] for row in app.folder(w.ADA, "Archive") if row["key"] == copy["key"]] == [True]


def test_a_star_on_a_conversations_row_goes_on_what_is_still_there(app, world):
    [row] = [row for row in app.folder(w.ADA, grouped=True) if row["key"] == world.key(CONFIRM)]
    world.server.hold("UID MOVE", user=w.ADA)
    assert app.file("archive", copy_of(row)).status == 200          # its latest message, alone
    try:
        assert app.flag("flagged", whole(row)).json["count"] == 1
    finally:
        world.server.let_go()
    app.settle()
    assert (on_server(world, CONFIRM), on_server(world, LUNCH)) == ([("Archive", False)], [("INBOX", True)])


@pytest.fixture
def silent(app, world):
    """The receipt, archived by a server that said nothing of it, so it may be at it still for a minute more."""
    copy = world.copy(RECEIPT)
    world.server.drop_after("UID MOVE", user=w.ADA)
    archived = app.file("archive", copy).json["undo_group"]
    app.settle()
    assert on_server(world, RECEIPT) == [("Archive", False)]
    with app.stopped(), store.write() as c:
        minute = int((app.clock.now + timedelta(minutes=1)).timestamp())
        c.execute("UPDATE mail_commands SET silent_until=? WHERE begun=1 AND applied=0", (minute,))
    return copy, archived


def starred_meanwhile(app, world, copy):
    """A star asked of it, whose try and the worker's both leave the server be."""
    since = world.mark()
    assert app.flag("flagged", copy).status == 200
    app.settle()
    app.work("commands")
    assert world.writes(since) == [], "the server may be at the change before it"
    assert app.get("/api/pending").json["waiting"] == 2


def test_what_is_asked_of_a_message_its_server_went_silent_on_waits_a_minute_then_goes(app, world, silent):
    copy, _ = silent
    starred_meanwhile(app, world, copy)
    app.clock.shift(timedelta(minutes=1))
    app.work("commands")                             # the move's end, which wakes the worker for the star
    app.work("commands")
    assert on_server(world, RECEIPT) == [("Archive", True)]
    assert app.get("/api/pending").json["waiting"] == 0


@pytest.mark.parametrize("taken_back_by", ["undo", "discard"])
def test_what_waited_behind_a_change_taken_back_goes_at_once(app, world, silent, taken_back_by):
    copy, archived = silent
    starred_meanwhile(app, world, copy)
    if taken_back_by == "undo":
        assert app.undo(archived).status == 200
    else:
        [archive] = [item for item in app.get("/api/pending").json["items"] if item["op"] == "archive"]
        assert app.command("discard_change", id=archive["id"]).status == 200
    app.work("commands")
    assert on_server(world, RECEIPT) == [("INBOX", True)], "back at a place of its own, and starred there"
    assert app.get("/api/pending").json["waiting"] == 0
