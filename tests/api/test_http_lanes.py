"""The lanes, over HTTP: Feed (`is:newsletter`) and Paper trail (`is:receipt`) are the lists the page and the Mac show
as lanes, and ask the search for with `lane`. A lane is the mail kept, as a folder's list is: what was deleted or is
junk is left out, wherever it is stored, and so is what a queued change is taking away. A search of the same words,
with no lane, still finds a message where it went."""
import pytest

from contract import keys
from fixtures import world as w

RECEIPT = "ada-inbox-05-receipt.eml"
PROMO = "ada-trash-01-promo.eml"        # a newsletter in the Trash as the world begins


def receipts(app, lane):
    """(folder, uid) of each receipt of Ada's, as the Paper trail lists them or as a search finds them."""
    return [(row["folder"], row["uid"]) for row in app.search("is:receipt", account=w.ADA, lane=lane)]


def on_server(world):
    """(folder, uid) of the receipt, where its server has it."""
    [(_, folder, uid, _)] = world.where(RECEIPT)["server"]
    return folder, uid


def test_the_feed_leaves_out_a_newsletter_in_the_trash_which_a_search_still_finds(app, world):
    trashed = world.key(PROMO)
    assert trashed in keys(app.search("is:newsletter"))
    assert trashed not in keys(app.search("is:newsletter", lane=True))


@pytest.mark.parametrize("verb, folder", [("trash", "Trash"), ("junk", "Junk")])
def test_a_receipt_deleted_or_marked_junk_leaves_the_paper_trail(app, world, verb, folder):
    assert receipts(app, lane=True) == [on_server(world)]
    assert app.file(verb, world.copy(RECEIPT)).status == 200
    app.settle()
    assert on_server(world)[0] == folder and receipts(app, lane=True) == []
    # The search finds it where it went, and the folder's next sync brings it no closer to the lane.
    assert receipts(app, lane=False) == [on_server(world)]
    app.work("sync", w.ADA, folder)
    assert receipts(app, lane=True) == []
    # Undone, it is back in the Inbox, and in the lane.
    assert app.undo().json["count"] == 1
    assert on_server(world)[0] == "INBOX" and receipts(app, lane=True) == [on_server(world)]


def test_a_receipt_archived_stays_on_the_paper_trail(app, world):
    assert app.file("archive", world.copy(RECEIPT)).status == 200
    app.settle()
    assert on_server(world)[0] == "Archive" and receipts(app, lane=True) == [on_server(world)]


def test_a_receipt_a_queued_move_is_taking_away_is_on_no_lane(app, world):
    world.server.add_folder(w.ADA, "Clients")
    world.queued_move(RECEIPT, "Clients")
    assert receipts(app, lane=True) == []
    app.work("commands")
    assert on_server(world)[0] == "Clients" and receipts(app, lane=True) == [on_server(world)]
