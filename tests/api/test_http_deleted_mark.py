"""A message another client left flagged \\Deleted, filed, lands without the mark, over HTTP: a plain server carries every
flag through COPY and MOVE (Dovecot does, and so does the fake), so its copy would go at that folder's next expunge.
The try takes the mark off the copy it landed (`ServerOps::apply`), by the UID the copy has there, on a server with
MOVE and on one without, with UIDPLUS's COPYUID and without, and the copy keeps its other flags (#33). Undo's move back
lands its copy unmarked too."""
import pytest

from fixtures import world as w

RECEIPT = "ada-inbox-05-receipt.eml"
CLIENTS = "Clients"


@pytest.mark.parametrize("uidplus", [True, False], ids=["copyuid", "no-uidplus"])
@pytest.mark.parametrize("has_move", [True, False], ids=["move", "copy-and-expunge"])
@pytest.mark.parametrize("verb, folder", [("archive", "Archive"), ("trash", "Trash"), ("move", CLIENTS)])
def test_a_message_flagged_deleted_lands_unmarked_where_it_was_filed(app, world, has_move, uidplus, verb, folder):
    # With UIDPLUS the try asks its flags before it moves and takes the copy's UID from COPYUID; without, it finds the
    # copy by Message-ID where it went.
    if not has_move:
        world.server.without.add("MOVE")
    if not uidplus:
        world.server.without.add("UIDPLUS")
    body = world.copy(RECEIPT)
    if verb == "move":
        world.server.add_folder(w.ADA, CLIENTS)
        body = {**body, "to": CLIENTS}
    world.server_flags(RECEIPT, "\\Deleted", "\\Flagged")
    assert app.post(f"/api/{verb}", body).status == 200
    app.settle()
    [(_, box, uid, flags)] = world.where(RECEIPT)["server"]
    assert (box, flags) == (folder, ["\\Flagged"])
    assert [(r["folder"], r["uid"]) for r in world.where(RECEIPT)["db"]] == [(folder, uid)]


@pytest.mark.parametrize("has_move", [True, False], ids=["move", "copy-and-expunge"])
@pytest.mark.parametrize("verb, folder", [("archive", "Archive"), ("trash", "Trash"), ("move", CLIENTS)])
def test_an_undo_of_one_flagged_deleted_brings_it_back_unmarked_and_listed_once(app, world, has_move, verb, folder):
    # Undo's move back (`ServerOps::move_by_msgid`) moves only a copy not flagged \Deleted, and lands it as it was but for
    # the mark: the Inbox holds it once, unmarked, at the UID its row names, and the folder it went to holds no copy.
    if not has_move:
        world.server.without.add("MOVE")
    body = world.copy(RECEIPT)
    if verb == "move":
        world.server.add_folder(w.ADA, CLIENTS)
        body = {**body, "to": CLIENTS}
    world.server_flags(RECEIPT, "\\Deleted", "\\Flagged")
    assert app.post(f"/api/{verb}", body).status == 200
    app.settle()
    undone = app.post("/api/undo", {})
    assert undone.status == 200, undone.json
    live = [(box, uid, flags) for _, box, uid, flags in world.where(RECEIPT)["server"] if "\\Deleted" not in flags]
    [(box, uid, flags)] = live
    assert (box, flags) == ("INBOX", ["\\Flagged"])
    assert [(r["folder"], r["uid"]) for r in world.where(RECEIPT)["db"]] == [("INBOX", uid)]
    assert [i["uid"] for i in app.get(f"/api/messages?account={w.ADA}&folder=INBOX").json["items"]
            if i["key"] == body["key"]] == [uid]
