"""A mark the queue gave up on, asked again; and a run of Tidy taken back whole by the group `/api/tidy` names."""
import stored as store
from fixtures import world as w
from world_helpers import server_boxes

RECEIPT = "ada-inbox-05-receipt.eml"
LUNCH = ("ada-inbox-01-lunch.eml", "ada-inbox-02-lunch-confirm.eml")


def test_a_mark_given_up_on_is_queued_again_and_goes_through(app, world):
    world.server.drop("SELECT", user=w.ADA)                     # the server away, so the star waits in the queue
    assert app.flag("flagged", world.copy(RECEIPT)).json["count"] == 1
    app.settle()
    world.server.fail("UID STORE", user=w.ADA)
    app.work("commands")
    [stuck] = app.get("/api/pending").json["items"]
    assert stuck["state"] == "error"
    assert app.command("retry_change", id=stuck["id"]).json["count"] == 1
    assert [item["state"] for item in app.get("/api/pending").json["items"]] in ([], ["queued"])
    app.work("commands")
    app.settle()
    assert app.get("/api/pending").json["items"] == []
    assert any("\\Flagged" in flags for *_, flags in world.where(RECEIPT)["server"]), world.where(RECEIPT)


def test_a_run_of_tidy_is_taken_back_whole(app, world, ai):
    with app.stopped(), store.write() as c:
        for name in LUNCH:
            store.save_summary(c, world.pk(name), "A summary.", 1, "info", "", "claude-opus-5-5",
                               "2026-11-02T11:00:00+00:00")
    assert app.post("/api/preferences", {"auto_tidy": True}).status == 200
    app.work("tidy")
    app.settle()
    run = app.get("/api/tidy").json
    assert run["group"] and run["filed"] == 2, run
    assert all(server_boxes(world, name) == [(w.ADA, "Archive")] for name in LUNCH)
    assert app.file("archive", world.copy(RECEIPT)).status == 200           # filed after it, and left where it went
    app.settle()
    r = app.undo(run["group"])
    assert (r.status, r.json["count"], r.json["failed"]) == (200, 2, 0), r.json
    app.settle()
    assert all(server_boxes(world, name) == [(w.ADA, "INBOX")] for name in LUNCH)
    assert server_boxes(world, RECEIPT) == [(w.ADA, "Archive")]
    assert app.get("/api/tidy").json["group"] is None
