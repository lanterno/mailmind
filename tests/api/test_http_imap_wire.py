"""No line break reaches an IMAP server, from the routes in: a folder name a request gives, a destination kept in the
queue, a Message-ID or a folder as the database holds it (a sender can fold the Message-ID header, so the ID stored holds
a line break) and a login typed into Settings. A line break in any of them would end the command and start another of
the sender's choosing.

core/crates/mm-imap/tests/quoting.rs holds the two ways onto a command line, and core/crates/mm-server/tests/imap_wire.rs
every call of a session, byte by byte. Here the world's IMAP server says what it was sent: each line it read must be a
command of the connection's own, in turn, and the mailbox the injected line names must still be there.
"""
import re
from urllib.parse import quote, urlencode

import pytest

import stored
from fixtures import world as w

RECEIPT = "ada-inbox-05-receipt.eml"
INJECTED = "\r\nA1 DELETE Archive"
EVIL = "Archive" + INJECTED
# What a command line of the server's starts with: its tag, MM and a count (mm-imap, session.rs: next_tag).
TAG = re.compile(r"MM\d+\Z")


def faults(world, since=0):
    """What is wrong with the lines the IMAP server read since `since`: one that is no command, one whose tag isn't
    this client's, one holding a CR or a NUL (a line ends at its LF, so an LF shows as a line that is no command), and
    any DELETE, which nothing here asks for."""
    wrong = []
    for c in world.server.commands[since:]:
        tag = c["line"].partition(" ")[0]
        if c["command"] == "?" or not TAG.match(tag):
            wrong.append(("not a command of this client's", c["line"]))
        if "\r" in c["line"] or "\x00" in c["line"]:
            wrong.append(("a stray line end or NUL", c["line"]))
        if c["command"] == "DELETE":
            wrong.append(("a mailbox deleted", c["line"]))
    return wrong


def clean(world, since=0):
    assert faults(world, since) == []
    for box in ("INBOX", "Archive"):
        assert world.server.mailbox(w.ADA, box) is not None, box
    return True


def test_a_broken_line_is_seen(app, world):
    """So that a clean wire below means a clean wire: what a line break would leave in the server's record is found."""
    app.work("sync", w.ADA, "INBOX")
    assert world.server.commands and faults(world) == []
    record = dict(world.server.commands[-1])
    for broken in ({"line": 'A1 DELETE Archive"', "command": "DELETE"}, {"line": 'Archive"', "command": "?"},
                   {"line": 'MM3 SELECT "IN\rBOX"'}, {"line": 'MM3 SELECT "IN\x00BOX"'}):
        world.server.commands.append({**record, **broken})
        assert faults(world), broken
        world.server.commands.pop()


@pytest.mark.parametrize("folder", ["INBOX\r\nA1 DELETE Archive", "INBOX\nA1 DELETE Archive", "IN\rBOX", "INBOX\x00",
                                    'INBOX"\r\nA1 DELETE Archive', "INBOX\r\n"])
def test_opening_or_reading_a_folder_with_an_injected_name(app, world, folder):
    since = world.mark()
    copy = world.copy(RECEIPT)
    for path in ("/api/messages?" + urlencode({"account": w.ADA, "folder": folder}),
                 "/api/message/body?" + urlencode({**copy, "folder": folder}),
                 "/api/message/body.html?" + urlencode({**copy, "folder": folder}),
                 f"/m/{quote(w.ADA)}/{quote(folder)}"):
        assert app.get(path, headers={"Sec-Fetch-Site": "same-origin"}).status < 500, path
    assert clean(world, since)


@pytest.mark.parametrize("dest", [EVIL, "Archive\nA1 DELETE Archive", "Arch\rive", "Archive\x00", 'Archive"\r\nA1 NOOP'])
def test_a_move_to_an_injected_folder_moves_nothing_and_sends_no_line_of_its_own(app, world, dest):
    since = world.mark()
    copy = world.copy(RECEIPT)
    for path, body in (("/api/move", {**copy, "dest": dest}), ("/api/bulk/move", {"copies": [copy], "dest": dest}),
                       ("/api/thread/move", {**copy, "dest": dest})):
        assert app.post(path, body).status == 400, path     # refused as it is read, before anything is queued
    app.settle()
    app.work("commands")
    assert clean(world, since) and world.writes(since) == []
    assert stored.q("SELECT id FROM mail_commands") == []
    assert [box for _, box, _, _ in world.where(RECEIPT)["server"]] == ["INBOX"]


@pytest.mark.parametrize("name", [EVIL, "Plans\nA1 DELETE Archive", "Pl\rans", "Plans\x00"])
def test_a_folder_made_renamed_or_deleted_under_an_injected_name(app, world, name):
    since = world.mark()
    for path, body in (("/api/folders/create", {"account": w.ADA, "name": name}),
                       ("/api/folders/rename", {"account": w.ADA, "folder": "Archive", "name": name}),
                       ("/api/folders/rename", {"account": w.ADA, "folder": name, "name": "Plans"}),
                       ("/api/folders/delete", {"account": w.ADA, "folder": name})):
        assert app.post(path, body).status in (400, 404), (path, body)
    app.settle()
    assert clean(world, since) and world.writes(since) == []


def test_a_queued_move_to_an_injected_folder(app, world):
    """As the queue would hold one a request had been let through with: the worker sends none of it."""
    with app.stopped():
        world.queued_move(RECEIPT, EVIL)
    since = world.mark()
    app.work("commands")
    assert clean(world, since) and world.writes(since) == []
    assert world.where(RECEIPT)["server"][0][1] == "INBOX"


def test_a_stored_message_id_holding_a_line_break(app, world):
    """As a folded header can leave it. A later try looks the message up by this id, and so does Undo."""
    pk = world.pk(RECEIPT)
    copy = world.copy(RECEIPT)
    with app.stopped():
        with stored.write() as c:
            c.execute("UPDATE messages SET message_id=? WHERE pk=?", ("<m@example.test>" + INJECTED, pk))
    since = world.mark()
    filed = app.post("/api/archive", copy)
    app.settle()
    app.work("commands")
    undone = app.post("/api/undo", {})
    app.settle()
    app.work("commands")
    # The move went, by its uid, and Undo's search for the message by its id didn't.
    assert (filed.status, undone.status) == (200, 409), (filed.body, undone.body)
    assert clean(world, since)
    [move] = world.writes(since)
    assert move.endswith(' UID MOVE %d "Archive"' % copy["uid"])


def test_a_stored_folder_holding_a_line_break(app, world):
    pk = world.pk(RECEIPT)
    with app.stopped():
        with stored.write() as c:
            c.execute("UPDATE messages SET folder=? WHERE pk=?", (EVIL, pk))
        world.cut_off(pk)                                      # its body to be asked of the server, in that folder
    copy = w.copy_of(pk)
    since = world.mark()
    opened = app.get("/api/message/body?" + urlencode(copy))
    framed = app.get("/api/message/body.html?" + urlencode(copy))
    filed = app.post("/api/archive", copy)
    app.settle()
    app.work("commands")
    # Its folder is asked of the server by no command: the server lists none of that name, so the copy is gone.
    assert (opened.status, framed.status, filed.status) == (404, 404, 404), (opened.body, filed.body)
    assert clean(world, since) and world.writes(since) == []
    assert not [c["line"] for c in world.server.commands[since:] if c["command"] in ("SELECT", "EXAMINE", "STATUS")]


TYPED_LOGINS = [("dee@example.test" + INJECTED, "app-password"), ("dee@example.test", "app-password" + INJECTED),
                ("dee@example.test\x00", "app-password"), ("dee@example.test", "app\npassword"),
                ("dee@example.test", "app-password\r\nA1 LOGOUT")]


@pytest.mark.parametrize("user, password", TYPED_LOGINS)
def test_trying_an_account_typed_with_a_line_break_in_its_login(app, world, user, password):
    """The settings page sends what was typed, to a host that was typed too, and answers with what the login said."""
    entry = world.add_account("dee@example.test")
    since = world.mark()
    r = app.post("/api/accounts/test", {"draft": {
        "email": user, "type": "imap", "host": entry["host"], "port": entry["port"], "starttls": True,
        "smtp_host": entry["smtp_host"], "smtp_port": entry["smtp_port"],
        "credential": {"style": "keychain", "value": password}}})
    assert r.status < 500 and (r.status != 200 or r.json["connect"] is False), r.body
    assert clean(world, since)
    assert [c["line"] for c in world.server.commands[since:] if c["command"] == "LOGIN"] == []
    assert world.smtp.commands_for("AUTH") == []


def test_trying_an_account_typed_with_a_quote_in_its_password_sends_one_login(app, world):
    """What a quoted string can carry goes, as one argument: the server reads the password that was typed."""
    typed = 'pa"ss\\ {5} word'
    entry = world.add_account("dee@example.test", password=typed)
    since = world.mark()
    r = app.post("/api/accounts/test", {"draft": {
        "email": "dee@example.test", "type": "imap", "host": entry["host"], "port": entry["port"], "starttls": True,
        "smtp_host": entry["smtp_host"], "smtp_port": entry["smtp_port"],
        "credential": {"style": "keychain", "value": typed}}})
    assert r.status == 200 and r.json["connect"] is True, r.body
    assert clean(world, since)
    assert len([c for c in world.server.commands[since:] if c["command"] == "LOGIN"]) == 1
