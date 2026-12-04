"""A send and a save each read only their own fields of a composition (`composition` in
core/crates/mm-server/src/routes/compose.rs): /api/send reads `send_after` and none of a save's `delete`, `autosave`
and `base_version`, and /api/draft reads those three and not `send_after`. A field of the wrong kind is a 400 on the
route that reads it, and goes unread on the other, which neither refuses nor uses it."""
import pytest

from fixtures import world as w

SAVE_ONLY = {"delete": "yes", "autosave": "yes", "base_version": "one"}


def new(**kw):
    return {"account": w.ADA, "mode": "new", "to": ["Lin Mori <lin@example.test>"], "subject": "Fabric order",
            "text": "Hi Lin,\n\nThe linen came in. Want half?\n\nAda", **kw}


def body_names(app, path):
    return {name for _, asked_path, part, name in app.asked() if asked_path == path and part == "body"}


def test_a_send_reads_send_after_and_refuses_one_of_the_wrong_kind(app):
    app.asked()
    assert app.post("/api/send", new(send_after="soon", idempotency_key="k-own-1")).status == 400
    assert "send_after" in body_names(app, "/api/send")


@pytest.mark.parametrize("name", sorted(SAVE_ONLY))
def test_a_save_reads_its_own_fields_and_refuses_one_of_the_wrong_kind(app, name):
    app.asked()
    assert app.post("/api/draft", new(**{name: SAVE_ONLY[name]})).status == 400
    assert name in body_names(app, "/api/draft")


def test_a_send_leaves_a_saves_fields_unread(app):
    app.asked()
    r = app.post("/api/send", new(idempotency_key="k-own-2", **SAVE_ONLY))
    assert r.status == 200 and r.json["ok"], r.json
    assert body_names(app, "/api/send").isdisjoint(SAVE_ONLY)


def test_a_save_leaves_a_sends_send_after_unread(app):
    app.asked()
    r = app.post("/api/draft", new(send_after="soon"))
    assert r.status == 200 and r.json["ok"], r.json
    assert "send_after" not in body_names(app, "/api/draft")
