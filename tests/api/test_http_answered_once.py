"""Routes whose successful JSON answer no other served test received, each asked once the way the page asks it, so the
answer is held to api/openapi.json as every served test's is (support/schema_document.py).

A run with SCHEMA_DOCUMENT_ANSWERED naming a folder says which of the document's answers no test receives
(`schema_document.answered`); these were among them."""
from fixtures import world as w


def test_a_task_is_added_listed_marked_done_and_removed(app, world):
    copy = world.copy("ada-inbox-05-receipt.eml")
    added = app.post("/api/tasks", {**copy, "title": "Pay the invoice", "due": "2026-11-09"})
    assert added.status == 200, added.body
    task = added.json["task"]
    assert (task["title"], task["key"], task["account"], task["done"]) == ("Pay the invoice", copy["key"], w.ADA, False)

    assert app.post("/api/tasks/done", {"id": task["id"], "done": True}).json == {"ok": True}
    assert [t["done"] for t in app.get("/api/tasks").json["items"] if t["id"] == task["id"]] == [True]

    assert app.post("/api/tasks/remove", {"id": task["id"]}).json == {"ok": True}
    assert [t for t in app.get("/api/tasks").json["items"] if t["id"] == task["id"]] == []


def test_an_event_from_a_message_is_a_calendar_file(app, world):
    copy = world.copy("ada-inbox-05-receipt.eml")
    r = app.post("/api/calendar/event", {**copy, "title": "Pick up the order", "start": "2026-11-10T09:00",
                                         "end": "2026-11-10T09:30", "place": "The shop"})
    assert r.status == 200, r.body
    assert r.json["ics"].startswith("BEGIN:VCALENDAR") and "SUMMARY:Pick up the order" in r.json["ics"]
