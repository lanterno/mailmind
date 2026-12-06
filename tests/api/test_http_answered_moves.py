"""A person's move is answered once it is accepted, over HTTP (#80): the row has left the lists and the Undo offer is
in the answer before the mail server is asked anything, and the move's try runs after the answer, as work the request
set going (`Filing::try_accepted`). What becomes of it is told through the events the clients already read: a move that
lands as `commands-changed`, one that must wait as `outbox` with the tray holding it, and one the server refuses as
`commands-changed`, its message listed where it was and the tray saying the server refused it."""
import threading

import problems
import stored
from event_stream import Stream
from fixtures import world as w
from world_helpers import server_boxes

RECEIPT = "ada-inbox-05-receipt.eml"


def rename(world, who, old, new, special):
    """`who`'s server keeps its folder `old` as `new` from now on, with what was in it, marked `special`."""
    with world.server.lock:
        boxes = world.server.accounts[who].mailboxes
        box = boxes.pop(old)
        box.name, box.special = new, special
        boxes[new] = box


def listed_in_inbox(app):
    return {(r["folder"], r["uid"]) for r in app.get(f"/api/messages?account={w.ADA}&folder=INBOX").json["items"]}


def test_a_move_is_answered_while_its_server_says_nothing_and_lands_once_it_answers(app, world):
    copy = world.copy(RECEIPT)
    world.server.hold("UID MOVE", user=w.ADA)               # the server is slow to answer the move
    answered = {}
    asking = threading.Thread(target=lambda: answered.update(r=app.post("/api/archive", copy)), daemon=True)
    asking.start()
    try:
        asking.join(5)
        assert not asking.is_alive(), "the answer waited for the mail server"
        r = answered["r"]
        assert (r.status, r.json) == (200, {"ok": True, "msg": "archived", "status": "accepted", "undoable": True})
        assert (copy["folder"], copy["uid"]) not in listed_in_inbox(app), "the row left the list with the answer"
        assert world.server.held(), "its try never reached the server"
        assert server_boxes(world, RECEIPT) == [(w.ADA, "INBOX")], "and it is still on its way"
    finally:
        world.server.let_go()
    app.settle()
    assert server_boxes(world, RECEIPT) == [(w.ADA, "Archive")]
    assert app.get("/api/pending").json["waiting"] == 0


def test_a_move_the_server_refuses_after_its_answer_is_listed_again_told_and_left_in_the_tray(app, world):
    s = Stream(app)
    s.frame()
    copy = world.copy(RECEIPT)
    world.server.fail("UID MOVE", user=w.ADA)
    world.server.fail("UID COPY", user=w.ADA)
    r = app.post("/api/archive", copy)
    assert (r.status, r.json["status"]) == (200, "accepted")
    app.settle()
    # The clients read it all again, and say the server refused the archive.
    assert s.event().split("\n")[1:] == ["event: commands-changed",
                                          'data: {"given_back": {"op": "archive", "why": "refused"}}']
    s.close()
    assert server_boxes(world, RECEIPT) == [(w.ADA, "INBOX")]
    assert (copy["folder"], copy["uid"]) in listed_in_inbox(app), "listed where it was"
    assert not stored.q("SELECT pk FROM messages WHERE pending_removal IS NOT NULL")
    tray = app.get("/api/pending").json
    assert [(i["op"], i["state"], i["error"]) for i in tray["items"]] == [("archive", "error", "refused")]
    assert (tray["waiting"], tray["stuck"]) == (0, 1)


def test_a_move_the_server_refuses_after_its_answer_leaves_nothing_for_undo_and_keeps_its_tray_row(app, world):
    """The answer offered an Undo, and the refusal said the move never happened: an Undo then finds nothing to take
    back, rather than saying "Undone" of it and dropping the tray's row."""
    world.server.fail("UID MOVE", user=w.ADA)
    world.server.fail("UID COPY", user=w.ADA)
    assert app.post("/api/archive", world.copy(RECEIPT)).json["undoable"]
    app.settle()
    assert app.post("/api/undo", {}).json == problems.not_found(empty=True)
    tray = app.get("/api/pending").json
    assert [(i["op"], i["state"], i["error"]) for i in tray["items"]] == [("archive", "error", "refused")]


def test_marked_rows_with_no_folder_to_go_to_are_listed_again_told_once_and_leave_nothing_in_the_tray(app, world):
    """An archive on an account with no Archive folder: the first try finds there is nowhere to go, and the rest are
    given back without asking the server, as no Retry would find a folder either. One toast, not one a message."""
    names = (RECEIPT, "ada-inbox-03-newsletter.eml", "ada-inbox-01-lunch.eml")
    rename(world, w.ADA, "Archive", "Old mail", special="")
    s = Stream(app)
    s.frame()
    since = world.mark()
    rows = [world.copy(name) for name in names]
    said = app.post("/api/bulk/file", {"verb": "archive", "rows": rows}).json
    assert (said["count"], said["failed"]) == (3, 0)
    app.settle()
    assert app.post("/api/undo", {}).json == problems.not_found(empty=True)
    app.post("/api/mute", world.copy("ada-inbox-04-ci.eml"))          # an event of its own, after whatever they told
    told = []
    while (frame := s.event().split("\n")[1:])[0] == "event: commands-changed":
        told.append(frame)
    s.close()
    assert told == [["event: commands-changed", 'data: {"given_back": {"op": "archive", "why": "no_folder"}}']]
    assert [c["command"] for c in world.server.commands[since:] if c["command"] == "LIST"] == ["LIST"]
    assert [server_boxes(world, name) for name in names] == [[(w.ADA, "INBOX")]] * 3
    assert {(r["folder"], r["uid"]) for r in rows} <= listed_in_inbox(app)
    assert not stored.q("SELECT pk FROM messages WHERE pending_removal IS NOT NULL")
    assert app.get("/api/pending").json["items"] == []


def test_marked_rows_are_answered_before_their_tries_and_each_lands_after(app, world):
    names = (RECEIPT, "ada-inbox-03-newsletter.eml")
    since = world.mark()
    world.server.hold("UID MOVE", user=w.ADA)
    answered = {}
    rows = [world.copy(name) for name in names]
    asking = threading.Thread(target=lambda: answered.update(r=app.post("/api/bulk/file", {"verb": "trash", "rows": rows})),
                              daemon=True)
    asking.start()
    try:
        asking.join(5)
        assert not asking.is_alive(), "the answer waited for the mail server"
        said = answered["r"].json
        assert (said["msg"], said["count"], said["failed"], said["queued"]) == ("filed", 2, 0, 0)
        assert world.server.held(), "the first try never reached the server"
    finally:
        world.server.let_go()
    app.settle()
    assert [server_boxes(world, name) for name in names] == [[(w.ADA, "Trash")]] * 2
    assert world.writes(since), "each went once its try came"
