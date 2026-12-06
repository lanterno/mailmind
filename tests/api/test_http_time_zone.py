"""A webmail person's time zone (POST /api/preferences `time_zone`), against the served program in people mode with the
install's mail server on fakes (install_mail.served_with_mail): the IANA name their browser gives, kept as a preference.

Their App reads the clock in it from the moment it is kept, with no new sign-in: a snooze to "tomorrow" wakes at eight in
the morning where they are. Each person's zone is their own, it outlives a restart, and "" is the server's own again. A
name the system has no zone file of, or one no zone can have, is refused and changes nothing. On a person's own machine
the machine's zone stands (conftest sets TZ to UTC), whatever the preference keeps.

The clock stands at conftest.NOW, Monday 2 November 2026 at noon UTC: nine in the evening in Tokyo, which keeps no
summer time.
"""
from datetime import datetime, timezone

import pytest

import conftest
import install_mail
import problems
from install_mail import ADA, BOB, inbox, message, signed_in, synced

# core/crates/mm-server/src/routes/preferences.rs: UNKNOWN_ZONE.
UNKNOWN_ZONE = "That isn’t a time zone this server knows."
# core/crates/mm-accounts/src/preferences.rs: what a name no zone can have is told.
NO_ZONE_NAME = "That isn’t a time zone’s name, such as Europe/Lisbon."


@pytest.fixture
def webmail(tiny_build, tmp_path_factory):
    with install_mail.served_with_mail(tiny_build, tmp_path_factory, conftest.NOW, conftest._home) as server:
        yield server


def at(month, day, hour):
    return int(datetime(2026, month, day, hour, tzinfo=timezone.utc).timestamp())


# Tuesday at eight in the morning: in UTC, and in Tokyo (23:00 UTC the evening before).
TOMORROW_UTC = at(11, 3, 8)
TOMORROW_TOKYO = at(11, 2, 23)


def tomorrow(browser):
    r = browser.get("/api/snooze/presets")
    assert r.status == 200, r
    return {p["preset"]: p["until"] for p in r.json["presets"]}["tomorrow"]


def keep_zone(browser, name):
    r = browser.post("/api/preferences", {"time_zone": name})
    assert r.status == 200, r
    assert r.json["preferences"]["time_zone"] == name
    return r


def test_a_snooze_wakes_in_the_zone_the_person_keeps_from_the_moment_they_keep_it(webmail):
    webmail.imap.deliver(ADA, "INBOX", message(ADA, "The linen order"))
    ada = signed_in(webmail, ADA)
    synced(webmail, ada)
    assert ada.get("/api/preferences").json["preferences"]["time_zone"] == ""
    assert tomorrow(ada) == TOMORROW_UTC, "the server's own zone until she keeps one"

    keep_zone(ada, "Asia/Tokyo")
    assert tomorrow(ada) == TOMORROW_TOKYO, "her App reads the clock in Tokyo at once"
    [item] = inbox(ada, ADA)
    r = ada.post("/api/snooze", {"key": item["key"], "folder": item["folder"], "uid": item["uid"], "preset": "tomorrow"})
    assert r.status == 200, r
    assert r.json["until"] == TOMORROW_TOKYO


def test_each_persons_zone_is_their_own(webmail):
    ada = signed_in(webmail, ADA)
    bob = signed_in(webmail, BOB)
    keep_zone(ada, "Asia/Tokyo")
    assert tomorrow(ada) == TOMORROW_TOKYO
    assert tomorrow(bob) == TOMORROW_UTC
    assert bob.get("/api/preferences").json["preferences"]["time_zone"] == ""


def test_the_zone_outlives_a_restart_and_none_is_the_servers_own_again(webmail):
    ada = signed_in(webmail, ADA)
    keep_zone(ada, "Asia/Tokyo")
    webmail.restart()
    ada = signed_in(webmail, ADA)
    assert ada.get("/api/preferences").json["preferences"]["time_zone"] == "Asia/Tokyo"
    assert tomorrow(ada) == TOMORROW_TOKYO, "her App opens in her zone"
    keep_zone(ada, "")
    assert tomorrow(ada) == TOMORROW_UTC


@pytest.mark.parametrize("name, said", [
    ("Mars/Olympus_Mons", UNKNOWN_ZONE),
    ("Asia/Tokio", UNKNOWN_ZONE),
    ("../../etc/passwd", NO_ZONE_NAME),
    ("/etc/localtime", NO_ZONE_NAME),
    ("EST5EDT,M3.2.0,M11.1.0", NO_ZONE_NAME),
])
def test_a_zone_the_server_doesnt_know_is_refused_and_changes_nothing(webmail, name, said):
    ada = signed_in(webmail, ADA)
    keep_zone(ada, "Asia/Tokyo")
    r = ada.post("/api/preferences", {"time_zone": name, "theme": "night"})
    assert (r.status, r.json) == (400, problems.refused(said))
    kept = ada.get("/api/preferences").json["preferences"]
    assert (kept["time_zone"], kept["theme"]) == ("Asia/Tokyo", "auto"), "the whole change refused"
    assert tomorrow(ada) == TOMORROW_TOKYO


def test_on_a_persons_own_machine_the_machines_zone_stands(app):
    assert tomorrow(app) == TOMORROW_UTC
    keep_zone(app, "Asia/Tokyo")
    assert tomorrow(app) == TOMORROW_UTC, "the machine's zone, which TZ names"
    r = app.post("/api/preferences", {"time_zone": "Mars/Olympus_Mons"})
    assert (r.status, r.json) == (400, problems.refused(UNKNOWN_ZONE)), "a name is judged on the desktop too"
