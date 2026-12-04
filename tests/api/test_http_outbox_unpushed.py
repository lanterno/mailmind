"""The outbox tray's saves not on their server yet, over HTTP (GET /api/outbox): `drafts` names a save once its push is
overdue, and `unpushed_drafts` every save not on its server yet, due or not, so removing an account warns of a draft
saved in the last minute too (#62). Neither names a draft whose send is queued. Which saves each holds is
core/crates/mm-compose/tests/outbox_counts.rs's."""
from datetime import datetime, timedelta, timezone

from fixtures import world as w


def save(app, subject, **kw):
    r = app.post("/api/draft", {"account": w.ADA, "mode": "new", "to": ["lin@example.test"], "subject": subject,
                                "text": "Two of each.", "autosave": True, **kw})
    assert r.status == 200 and r.json["pushed"] is False, r.json
    return r.json


def tray(app):
    t = app.get("/api/outbox").json
    return [d["id"] for d in t["drafts"]], [(d["id"], d["account"], d["subject"]) for d in t["unpushed_drafts"]]


def test_a_draft_saved_a_moment_ago_is_named_before_its_push_is_due(app):
    saved = save(app, "Swatch order")
    assert tray(app) == ([], [(saved["draft_id"], w.ADA, "Swatch order")])
    app.clock.shift(timedelta(minutes=2))
    assert tray(app) == ([saved["draft_id"]], [(saved["draft_id"], w.ADA, "Swatch order")])
    app.work("drafts")
    assert tray(app) == ([], [])


def test_a_draft_whose_send_is_queued_is_named_by_neither(app):
    saved = save(app, "Fabric order")
    at = int(datetime(2026, 11, 2, 18, 0, tzinfo=timezone.utc).timestamp())
    sent = app.post("/api/send", {"account": w.ADA, "mode": "new", "to": ["lin@example.test"], "subject": "Fabric order",
                                  "text": "Two of each.", "draft_id": saved["draft_id"], "send_after": at,
                                  "idempotency_key": "k-unpushed"})
    assert sent.json["ok"], sent.json
    assert tray(app) == ([], [])
