"""A message another client left flagged \\Deleted, filed, lands without the mark, over HTTP: a plain server carries every
flag through COPY and MOVE (Dovecot does, and so does the fake), so its copy would go at that folder's next expunge.
The try takes the mark off the copy it landed (`ServerOps::apply`), by the UID the copy has there, on a server with
MOVE and on one without, and the copy keeps its other flags (#33)."""
import pytest

from fixtures import world as w

RECEIPT = "ada-inbox-05-receipt.eml"
CLIENTS = "Clients"


@pytest.mark.parametrize("has_move", [True, False], ids=["move", "copy-and-expunge"])
@pytest.mark.parametrize("verb, folder", [("archive", "Archive"), ("trash", "Trash"), ("move", CLIENTS)])
def test_a_message_flagged_deleted_lands_unmarked_where_it_was_filed(app, world, has_move, verb, folder):
    if not has_move:
        world.server.without.add("MOVE")
    body = world.copy(RECEIPT)
    if verb == "move":
        world.server.add_folder(w.ADA, CLIENTS)
        body = {**body, "to": CLIENTS}
    world.server_flags(RECEIPT, "\\Deleted", "\\Flagged")
    assert app.post(f"/api/{verb}", body).status == 200
    [(_, box, uid, flags)] = world.where(RECEIPT)["server"]
    assert (box, flags) == (folder, ["\\Flagged"])
    assert [(r["folder"], r["uid"]) for r in world.where(RECEIPT)["db"]] == [(folder, uid)]
