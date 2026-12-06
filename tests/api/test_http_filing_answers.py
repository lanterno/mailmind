"""Three POSTs answered in full: marked rows filed (/api/bulk/file), a change the queue gave up on tried again
(/api/pending/retry), and a run of Tidy taken back whole (/api/tidy/undo). Each 200 is held to its schema in
api/openapi.json as every answer is (conftest.py), and each test says what the answer changed on the server."""
from fixtures import world as w

RECEIPT = "ada-inbox-05-receipt.eml"
LUNCH = ("ada-inbox-01-lunch.eml", "ada-inbox-02-lunch-confirm.eml")
NOW = "2026-11-02T11:00:00+00:00"


def boxes(world, name):
    return {box for _, box, *_ in world.where(name)["server"]}


def test_marked_rows_are_archived_together(app, world):
    r = app.post("/api/bulk/file", {"verb": "archive", "rows": [world.copy(RECEIPT), world.copy(LUNCH[0])]})
    app.settle()
    assert r.status == 200, r.json
    assert (r.json["ok"], r.json["count"], r.json["failed"], r.json["partial"]) == (True, 2, 0, False)
    assert r.json["undoable"]
    app.work("commands")
    app.settle()
    for name in (RECEIPT, LUNCH[0]):
        assert "INBOX" not in boxes(world, name), name


def test_a_change_given_up_on_is_queued_again_and_goes_through(app, world):
    world.server.drop("SELECT", user=w.ADA)                     # the server away, so the star waits in the queue
    assert app.post("/api/flag", {**world.copy(RECEIPT), "flag": "flagged", "on": True}).json["status"] == "queued"
    world.server.fail("UID STORE", user=w.ADA)
    app.work("commands")
    [stuck] = app.get("/api/pending").json["items"]
    assert stuck["state"] == "error"
    r = app.post("/api/pending/retry", {"id": stuck["id"]})
    assert (r.status, r.json) == (200, {"ok": True})
    assert [item["state"] for item in app.get("/api/pending").json["items"]] in ([], ["queued"])
    app.work("commands")
    app.settle()
    assert app.get("/api/pending").json["items"] == []
    assert any("\\Flagged" in flags for *_, flags in world.where(RECEIPT)["server"]), world.where(RECEIPT)


def test_a_run_of_tidy_is_taken_back_whole(app, world, ai):
    import stored as store
    with app.stopped():
        c = store.conn()
        try:
            for name in LUNCH:
                store.save_summary(c, world.pk(name), "A summary.", 1, "info", "", "claude-opus-5-5", NOW)
            c.commit()
        finally:
            c.close()
    assert app.post("/api/preferences", {"auto_tidy": True}).status == 200
    app.work("tidy")
    app.settle()
    run = app.get("/api/tidy").json
    assert run["group"] and run["filed"] == 2, run
    assert all("INBOX" not in boxes(world, name) for name in LUNCH)
    r = app.post("/api/tidy/undo", {"group": run["group"]})
    assert r.status == 200, r.json
    assert r.json["ok"] and r.json["reversed"] == 2 and not r.json["failed"], r.json
    app.settle()
    assert all("INBOX" in boxes(world, name) for name in LUNCH)
    assert app.get("/api/tidy").json["group"] is None
