"""The lanes, over HTTP: Feed (`is:newsletter`) and Paper trail (`is:receipt`) are the lists the page and the Mac show
as lanes, and ask the search for with `lane`. A lane is the mail kept, as a folder's list is: what was deleted or is
junk is left out, wherever it is stored, and so is what a queued change is taking away. The Feed is what is still to be
read, so a newsletter archived leaves it; the Paper trail keeps its receipts wherever they were put away. A search of the
same words, with no lane, still finds a message where it went."""
import pytest

from contract import keys
from fixtures import world as w

RECEIPT = "ada-inbox-05-receipt.eml"
NEWS = "ada-inbox-03-newsletter.eml"
PROMO = "ada-trash-01-promo.eml"        # a newsletter in the Trash as the world begins


def places(rows):
    return [(row["folder"], row["uid"]) for row in rows]


def receipts(app, **lane):
    """(folder, uid) of each receipt of Ada's, as the Paper trail lists them or as a search finds them."""
    return places(app.search("is:receipt", account=w.ADA, **lane))


def feed(app, account=w.ADA):
    return places(app.search("is:newsletter", account=account, lane="feed"))


def on_server(world, name=RECEIPT):
    """(folder, uid) of a message, where its server has it."""
    [(_, folder, uid, _)] = world.where(name)["server"]
    return folder, uid


def test_the_feed_leaves_out_a_newsletter_in_the_trash_which_a_search_still_finds(app, world):
    trashed = world.key(PROMO)
    assert trashed in keys(app.search("is:newsletter"))
    assert trashed not in keys(app.search("is:newsletter", lane="feed"))


@pytest.mark.parametrize("verb, folder", [("trash", "Trash"), ("junk", "Junk")])
def test_a_receipt_deleted_or_marked_junk_leaves_the_paper_trail(app, world, verb, folder):
    assert receipts(app, lane="papertrail") == [on_server(world)]
    assert app.file(verb, world.copy(RECEIPT)).status == 200
    app.settle()
    assert on_server(world)[0] == folder and receipts(app, lane="papertrail") == []
    # The search finds it where it went, and the folder's next sync brings it no closer to the lane.
    assert receipts(app) == [on_server(world)]
    app.work("sync", w.ADA, folder)
    assert receipts(app, lane="papertrail") == []
    # Undone, it is back in the Inbox, and in the lane.
    assert app.undo().json["count"] == 1
    assert on_server(world)[0] == "INBOX" and receipts(app, lane="papertrail") == [on_server(world)]


def test_a_receipt_archived_stays_on_the_paper_trail(app, world):
    assert app.file("archive", world.copy(RECEIPT)).status == 200
    app.settle()
    assert on_server(world)[0] == "Archive" and receipts(app, lane="papertrail") == [on_server(world)]


def test_a_receipt_a_queued_move_is_taking_away_is_on_no_lane(app, world):
    world.server.add_folder(w.ADA, "Clients")
    world.queued_move(RECEIPT, "Clients")
    assert receipts(app, lane="papertrail") == []
    app.work("commands")
    assert on_server(world)[0] == "Clients" and receipts(app, lane="papertrail") == [on_server(world)]


def test_a_newsletter_archived_leaves_the_feed_and_an_undo_has_it_there_again(app, world):
    assert feed(app) == [on_server(world, NEWS)]
    assert app.file("archive", world.copy(NEWS)).status == 200
    app.settle()
    assert on_server(world, NEWS)[0] == "Archive" and feed(app) == []
    app.work("sync", w.ADA, "Archive")                                      # nor does the folder's next sync bring it back
    assert feed(app) == []
    assert on_server(world, NEWS) in places(app.search("is:newsletter", account=w.ADA))
    assert app.undo().json["count"] == 1
    assert on_server(world, NEWS)[0] == "INBOX" and feed(app) == [on_server(world, NEWS)]


def test_a_newsletter_filed_in_a_folder_of_its_own_stays_in_the_feed(app, world):
    world.server.add_folder(w.ADA, "Newsletters")
    world.queued_move(NEWS, "Newsletters")
    app.work("commands")
    assert on_server(world, NEWS)[0] == "Newsletters" and feed(app) == [on_server(world, NEWS)]


def test_a_newsletter_archived_on_gmail_leaves_the_feed(app, world):
    """All Mail holds it from the first, and once it has left the Inbox nothing else does."""
    assert world.server.deliver(w.CY, "INBOX", w.variant(NEWS, Message_ID="<issue-9@loom.example.test>", To=w.CY))
    world.sync(w.CY, "INBOX")
    [(folder, uid)] = feed(app, w.CY)
    [row] = app.search("is:newsletter", account=w.CY, lane="feed")
    assert folder == "INBOX" and app.file("archive", row).status == 200
    app.settle()
    assert feed(app, w.CY) == []
    assert keys(app.search("is:newsletter", account=w.CY)) == [row["key"]]
