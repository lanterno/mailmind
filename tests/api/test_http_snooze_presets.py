"""When each snooze preset would wake, over HTTP (GET /api/snooze/presets), as the snooze menu says beneath each: in the menu's
order, worked out as a snooze with that preset works it out, on the person's own clock. The clock stands at conftest.NOW, a
Monday at noon, in UTC (conftest sets TZ). How each preset's time is reached is core/crates/mm-attention/tests/attention.rs's.
"""
from datetime import datetime, timezone

import conftest

PRESETS = ["later_today", "tomorrow", "weekend", "next_week"]


def at(month, day, hour, minute=0):
    return int(datetime(2026, month, day, hour, minute, tzinfo=timezone.utc).timestamp())


def wakes(app):
    r = app.get("/api/snooze/presets")
    assert r.status == 200, r.json
    return r.json


def test_each_preset_says_when_it_wakes_in_the_menus_order(app):
    assert conftest.NOW == datetime(2026, 11, 2, 12, 0, tzinfo=timezone.utc)          # a Monday at noon
    assert wakes(app) == {"presets": [
        {"preset": "later_today", "until": at(11, 2, 15)},
        {"preset": "tomorrow", "until": at(11, 3, 8)},
        {"preset": "weekend", "until": at(11, 7, 8)},
        {"preset": "next_week", "until": at(11, 9, 8)},
    ]}


def test_late_in_the_evening_later_today_wakes_the_next_morning(app):
    app.clock.move_to(datetime(2026, 11, 2, 22, 30, tzinfo=timezone.utc))
    assert wakes(app)["presets"][0] == {"preset": "later_today", "until": at(11, 3, 8)}


def test_each_wakes_when_a_snooze_with_it_says_it_will(app, world):
    said = {p["preset"]: p["until"] for p in wakes(app)["presets"]}
    names = ["ada-inbox-01-lunch.eml", "ada-inbox-03-newsletter.eml", "ada-inbox-11-html-cid.eml", "bea-inbox-01-client.eml"]
    for preset, name in zip(PRESETS, names):
        r = app.post("/api/snooze", {**world.copy(name), "preset": preset})
        assert r.status == 200, r.json
        assert r.json["until"] == said[preset], preset


def test_it_reads_nothing_and_a_read_only_process_answers_the_same(app):
    before = wakes(app)
    app.env["MAILMIND_PROFILE"] = "read-only"
    app.restart()
    assert wakes(app) == before
