"""Hundreds of messages filed with one command and taken back with one Undo, over the wire: a handful of IMAP commands
for each two hundred, never several for each message (docs/writes-and-undo.md, "Moves alike go together"). What becomes
of each where something goes wrong is core/crates/mm-server/tests/many_at_once.rs's."""
from collections import Counter

import pytest

from fixtures import world as w

LUNCH = "ada-inbox-02-lunch-confirm.eml"
MANY = 250                              # one turn of the account's gate, and a part of the next
CONNECTION = {"CAPABILITY", "STARTTLS", "LOGIN", "ENABLE", "NOOP", "UNSELECT", "LOGOUT", "IDLE"}


def asked(world, since):
    """How many of each command the server was sent since then, but for those that open a connection or keep it."""
    return Counter(c["command"] for c in world.server.commands[since:] if c["command"] not in CONNECTION)


@pytest.mark.parametrize("account, archive, change, out, home", [
    (w.ADA, "Archive", "UID MOVE", 8, 12), (w.CY, "[Gmail]/All Mail", "UID STORE", 24, 30)])
def test_hundreds_are_filed_and_taken_back_in_a_few_commands(app, world, account, archive, change, out, home):
    """Gmail's archive takes a label off each, and says of none where it is in All Mail, so those are searched for, forty
    Message-IDs to a search."""
    for n in range(MANY):
        world.server.deliver(account, "INBOX", w.variant(LUNCH, Message_ID=f"<many-{n}@example.test>", To=account,
                                                         Subject=f"Letter {n}"))
    app.work("sync", account, "INBOX")
    letters = [r for r in app.rows("folder", account=account, folder="INBOX", grouped=False)
               if r["subject"].startswith("Letter ")]
    assert len(letters) == MANY

    since = world.mark()
    filed = app.file("archive", *[{k: r[k] for k in ("key", "folder", "uid")} for r in letters]).json
    assert (filed["count"], filed["failed"]) == (MANY, 0)
    app.settle()
    app.work("commands")
    went = asked(world, since)
    assert went[change] == 2 and sum(went.values()) <= out, went
    in_the_archive = {r["subject"] for r in app.rows("folder", account=account, folder=archive, grouped=False)}
    assert {r["subject"] for r in letters} <= in_the_archive

    since = world.mark()
    undone = app.undo(filed["undo_group"]).json
    assert (undone["count"], undone["failed"]) == (MANY, 0)
    back = asked(world, since)
    assert back[change] == 2 and sum(back.values()) <= home, back
    shown = [r["subject"] for r in app.rows("folder", account=account, folder="INBOX", grouped=False)]
    assert sorted(s for s in shown if s.startswith("Letter ")) == sorted(r["subject"] for r in letters)
