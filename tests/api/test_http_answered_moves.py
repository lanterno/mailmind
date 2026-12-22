"""A person's move is answered once it is accepted, over HTTP (#80): the row has left the lists and the Undo offer is
in the answer before the mail server is asked anything, and the move's try runs after the answer, as work the request
set going (`Filing::try_accepted`). What becomes of it is told through the events the clients already read: a move that
lands as `commands-changed`, one that must wait as `outbox` with the tray holding it, and one the server refuses as
`commands-changed`, its message listed where it was and the tray saying the server refused it."""
import threading

import problems
import stored
from contract import copy_of
from event_stream import Stream
from fixtures import world as w
from world_helpers import server_boxes

REFUSED = [("archive", "error", "refused")]             # what the tray says of an archive its server refused
RECEIPT = "ada-inbox-05-receipt.eml"


def rename(world, who, old, new, special):
    """`who`'s server keeps its folder `old` as `new` from now on, with what was in it, marked `special`."""
    with world.server.lock:
        boxes = world.server.accounts[who].mailboxes
        box = boxes.pop(old)
        box.name, box.special = new, special
        boxes[new] = box


def inbox(app):
    """The copies Ada's Inbox lists."""
    return [copy_of(row) for row in app.folder(w.ADA)]


def undo_gone(filed):
    """The event that says nothing is left to take back of what a command, by its answer, did."""
    return ["event: undo-gone", f'data: {{"group": "{filed.json["undo_group"]}"}}']


def in_tray(app):
    return [(i["op"], i["state"], i["error"]) for i in app.get("/api/pending").json["items"]]


def answered_unheard(world, ask):
    """What `ask` was answered while Ada's server says nothing to the first move it is sent."""
    world.server.hold("UID MOVE", user=w.ADA)
    answered = []
    asking = threading.Thread(target=lambda: answered.append(ask()), daemon=True)
    asking.start()
    asking.join(5)
    assert not asking.is_alive(), "the answer waited for the mail server"
    assert world.server.held(), "its try never reached the server"
    return answered[0]


def test_a_move_is_answered_while_its_server_says_nothing_and_lands_once_it_answers(app, world):
    copy = world.copy(RECEIPT)
    try:
        r = answered_unheard(world, lambda: app.file("archive", copy))
        assert (r.status, r.json["count"], r.json["filed"]) == (200, 1, [copy])
        assert r.json["undo_group"], "the answer offers an Undo"
        assert copy not in inbox(app), "the row left the list with the answer"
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
    filed = app.file("archive", copy)
    assert filed.status == 200
    app.settle()
    # The clients read it all again, say the server refused the archive, and offer its Undo no more.
    assert s.event().split("\n")[1:] == ["event: commands-changed",
                                          'data: {"given_back": {"op": "archive", "why": "refused"}}']
    assert s.event().split("\n")[1:] == undo_gone(filed)
    s.close()
    assert server_boxes(world, RECEIPT) == [(w.ADA, "INBOX")]
    assert copy in inbox(app), "listed where it was"
    assert not stored.q("SELECT pk FROM messages WHERE pending_removal IS NOT NULL")
    tray = app.get("/api/pending").json
    assert (tray["waiting"], tray["stuck"], in_tray(app)) == (0, 1, REFUSED)


def test_a_move_the_server_refuses_after_its_answer_leaves_nothing_for_undo_and_keeps_its_tray_row(app, world):
    """The answer offered an Undo, and the refusal said the move never happened: an Undo then finds nothing to take
    back, rather than saying "Undone" of it and dropping the tray's row."""
    world.server.fail("UID MOVE", user=w.ADA)
    world.server.fail("UID COPY", user=w.ADA)
    group = app.file("archive", world.copy(RECEIPT)).json["undo_group"]
    app.settle()
    for undone in (app.undo(group), app.undo()):
        assert (undone.status, undone.json) == (404, problems.not_found(empty=True))
    assert in_tray(app) == REFUSED


def test_marked_rows_with_no_folder_to_go_to_are_listed_again_told_once_and_leave_nothing_in_the_tray(app, world):
    """An archive on an account with no Archive folder: the first try finds there is nowhere to go, and the rest are
    given back without asking the server, as no Retry would find a folder either. One toast, not one a message."""
    names = (RECEIPT, "ada-inbox-03-newsletter.eml", "ada-inbox-01-lunch.eml")
    rename(world, w.ADA, "Archive", "Old mail", special="")
    s = Stream(app)
    s.frame()
    since = world.mark()
    rows = [world.copy(name) for name in names]
    filed = app.file("archive", *rows)
    assert (filed.json["count"], filed.json["failed"]) == (3, 0)
    app.settle()
    assert app.undo().json == problems.not_found(empty=True)
    app.command("mute", world.copy("ada-inbox-04-ci.eml"))            # an event of its own, after whatever they told
    told = []
    while (frame := s.event().split("\n")[1:])[0] != "event: mute":
        told.append(frame)
    s.close()
    # The lists are read again as the first is told of, and once more as the rest are back.
    assert told == [["event: commands-changed", 'data: {"given_back": {"op": "archive", "why": "no_folder"}}'],
                    undo_gone(filed), ["event: commands-changed", "data: {}"]]
    assert [c["command"] for c in world.server.commands[since:] if c["command"] == "LIST"] == ["LIST"]
    assert [server_boxes(world, name) for name in names] == [[(w.ADA, "INBOX")]] * 3
    listed = inbox(app)
    assert all(row in listed for row in rows)
    assert not stored.q("SELECT pk FROM messages WHERE pending_removal IS NOT NULL")
    assert in_tray(app) == []


def test_marked_rows_are_answered_before_their_tries_and_each_lands_after(app, world):
    names = (RECEIPT, "ada-inbox-03-newsletter.eml")
    since = world.mark()
    rows = [world.copy(name) for name in names]
    try:
        said = answered_unheard(world, lambda: app.file("trash", *rows)).json
        assert (said["count"], said["failed"], said["filed"]) == (2, 0, rows)
    finally:
        world.server.let_go()
    app.settle()
    assert [server_boxes(world, name) for name in names] == [[(w.ADA, "Trash")]] * 2
    assert world.writes(since), "each went once its try came"
