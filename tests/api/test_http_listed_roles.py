"""Which folder plays which part to a search, over HTTP: what the account's server said of it in its last LIST, its
SPECIAL-USE attribute first, and its name only where no LIST has said. A Trash folder of any name, in any language, is
Trash: a lane, which is the mail kept, leaves out what is in it, as it does what is in a folder named Trash. A search
with no lane still finds the message where it is."""
from fixtures import world as w

PAPIERKORB = "Papierkorb"           # Trash, as a German server names it: nothing in the name says so here
ISSUE = "<issue-in-the-papierkorb@loom.example.test>"


def found(app, lane=False):
    """(folder, uid) of each newsletter of Ada's, as the Feed lists them or as a search finds them."""
    return [(row["folder"], row["uid"]) for row in app.search("is:newsletter", account=w.ADA, lane=lane)]


def test_a_trash_folder_of_another_name_is_trash_to_a_lane_once_its_server_has_said_so(app, world):
    world.server.add_folder(w.ADA, PAPIERKORB, special="\\Trash")
    uid = world.server.deliver(w.ADA, PAPIERKORB, w.variant("ada-inbox-03-newsletter.eml", Message_ID=ISSUE))
    app.work("sync", w.ADA, PAPIERKORB)
    assert (PAPIERKORB, uid) in found(app)
    # The rail's LIST says which part the folder plays: its role there, and from then on to a search.
    rail = {f["name"]: f["role"] for f in app.get(f"/api/folders?account={w.ADA}").json["folders"]}
    assert rail[PAPIERKORB] == "trash"
    assert (PAPIERKORB, uid) not in found(app, lane=True)
    # A search with no lane finds it where it is, as it does mail in a folder named Trash.
    assert (PAPIERKORB, uid) in found(app)


def test_a_folder_of_that_name_the_server_marks_as_nothing_is_a_folder_like_any_other(app, world):
    world.server.add_folder(w.ADA, PAPIERKORB)
    uid = world.server.deliver(w.ADA, PAPIERKORB, w.variant("ada-inbox-03-newsletter.eml", Message_ID=ISSUE))
    app.work("sync", w.ADA, PAPIERKORB)
    assert app.get(f"/api/folders?account={w.ADA}").status == 200
    assert (PAPIERKORB, uid) in found(app, lane=True)
