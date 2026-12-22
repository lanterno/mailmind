"""Mail MailMind filed is found where it went at once, over HTTP: a message archived, marked junk, trashed or moved
keeps its row, under the folder and uid the server gave its copy there, so search finds it before that folder is
synced or opened again, and the folder's next sync stores no second row of it. Gmail's archive leaves the message in
All Mail, where it is found the same way, and an Undo takes the row back to the Inbox with the message."""
import pytest

from fixtures import world as w

RECEIPT = "ada-inbox-05-receipt.eml"
PARCEL = "cy-inbox-03-unrelated.eml"
CLIENTS = "Clients"
ALL_MAIL = "[Gmail]/All Mail"


def found_once(app, world, name, words):
    """Where the message is on its server, which is where the database has its only row and a search for `words` finds
    it: its folder there."""
    [(account, folder, uid, _)] = world.where(name)["server"]
    assert [(row["folder"], row["uid"]) for row in world.where(name)["db"]] == [(folder, uid)]
    assert [(row["folder"], row["uid"]) for row in app.search(words, account=account)] == [(folder, uid)]
    return folder


@pytest.mark.parametrize("verb, folder", [("archive", "Archive"), ("junk", "Junk"), ("trash", "Trash"),
                                          ("move", CLIENTS)])
def test_mail_filed_is_found_at_once_under_the_folder_and_uid_it_has_there(app, world, verb, folder):
    world.server.add_folder(w.ADA, CLIENTS)                                 # a folder never synced
    receipt = world.copy(RECEIPT)
    r = app.move(CLIENTS, receipt) if verb == "move" else app.file(verb, receipt)
    assert r.status == 200, r.json
    app.settle()
    assert found_once(app, world, RECEIPT, "receipt 1042") == folder
    # The folder's next sync finds the copy already stored, and keeps one row of it.
    app.work("sync", w.ADA, folder)
    assert found_once(app, world, RECEIPT, "receipt 1042") == folder


def test_gmails_archive_is_found_at_once_in_all_mail(app, world):
    assert app.file("archive", world.copy(PARCEL)).status == 200
    app.settle()
    assert found_once(app, world, PARCEL, "parcel delivery") == ALL_MAIL


def test_a_move_the_worker_applies_is_found_under_its_folder_too(app, world):
    world.server.add_folder(w.ADA, CLIENTS)
    world.queued_move(RECEIPT, CLIENTS)
    assert app.search("receipt 1042", account=w.ADA) == []                  # on its way: listed nowhere yet
    app.work("commands")
    assert found_once(app, world, RECEIPT, "receipt 1042") == CLIENTS


def test_a_filing_undone_is_back_in_the_inbox_and_gone_from_where_it_went(app, world):
    assert app.file("archive", world.copy(RECEIPT)).status == 200
    app.settle()
    assert app.undo().json["count"] == 1
    assert found_once(app, world, RECEIPT, "receipt 1042") == "INBOX"
