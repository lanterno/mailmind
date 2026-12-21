"""When a webmail person's session ends, against the served program in people mode (served.served_people) and the fake
provider it signs people in through (fakes/oidc_server.py): signing out, signing in again, too many sessions, the
provider no longer letting them in (the front's liveness check, every `LIVENESS_EVERY`), and a sign-in whose account
comes back with another address.

The liveness check runs on the program's own timer, in real time whatever its frozen clock says, so the test of it
waits for up to a minute.
"""
import time
from datetime import timedelta

import pytest

import conftest
import served
from app_client import AppClient
from event_stream import Stream

ADA = "ada@example.test"
BOB = "bob@example.test"
SESSION = "__Host-mm_session"
# mm-server, front.rs: LIVENESS_EVERY, how often each signed-in person is asked of the provider.
LIVENESS_EVERY = 60
# mm-server, sessions.rs: PER_PERSON, the sessions a person may have at once.
PER_PERSON = 10


@pytest.fixture
def webmail(tiny_build, tmp_path_factory):
    with served.served_people(tiny_build, tmp_path_factory, conftest.NOW, conftest._home) as server:
        yield server


def signed_in(webmail, email):
    """A browser of its own on the same install, `email` signed in on it."""
    browser = AppClient(webmail.port)
    back = browser.sign_in(webmail.provider, email)
    assert back.status == 303, back
    return browser


def with_session(webmail, session):
    """A browser that carries `session` as its cookie, and nothing else."""
    browser = AppClient(webmail.port)
    browser.cookies[SESSION] = session
    return browser


def test_signing_out_clears_the_cookie_and_ends_that_session_alone(webmail):
    webmail.sign_in(ADA)
    other_tab = signed_in(webmail, ADA)
    out = webmail.sign_out()
    assert out.status == 303
    cleared = [c for c in out.headers.get("set-cookie", "").split(", ") if c.startswith(SESSION + "=")]
    assert cleared and "Max-Age=0" in cleared[0]
    assert SESSION not in webmail.cookies
    assert webmail.get("/api/accounts").status == 401
    assert other_tab.get("/api/accounts").status == 200, "ada's other browser stays signed in"


def test_signing_in_again_gives_a_new_session_and_ends_the_old_one(webmail):
    webmail.sign_in(ADA)
    first = webmail.cookies[SESSION]
    assert webmail.sign_in(ADA).status == 303
    second = webmail.cookies[SESSION]
    assert second != first
    assert webmail.get("/api/accounts").status == 200
    assert with_session(webmail, first).get("/api/accounts").status == 401


def test_one_session_too_many_ends_the_oldest(webmail):
    browsers = []
    for _ in range(PER_PERSON + 1):
        browsers.append(signed_in(webmail, ADA))
        webmail.clock.shift(timedelta(seconds=1))       # the oldest is the one begun first, on the frozen clock
    assert [b.get("/api/accounts").status for b in browsers] == [401] + [200] * PER_PERSON
    # Another person's sessions count apart.
    assert signed_in(webmail, BOB).get("/api/accounts").status == 200
    assert browsers[1].get("/api/accounts").status == 200


def signed_out(webmail):
    """Whether the liveness check has said it signed someone out."""
    with open(webmail.log_path, encoding="utf-8", errors="replace") as log:
        return "people were signed out" in log.read()


def test_someone_the_provider_disables_is_signed_out_with_their_stream_and_their_app_closed(webmail):
    webmail.sign_in(ADA)
    bob = signed_in(webmail, BOB)
    assert webmail.post("/api/preferences", {"draft_ahead": True}).status == 200
    assert webmail.open_apps() == 2
    listening = Stream(webmail)
    try:
        assert listening.status == 200
        listening.frame()
        listening.sock.settimeout(LIVENESS_EVERY + 30)      # longer than the stream's keepalives are apart
        webmail.provider.disable(ADA)
        deadline = time.monotonic() + LIVENESS_EVERY + 20
        while (frame := listening.frame()) != "":
            assert frame == ": keepalive", frame
            assert time.monotonic() < deadline, "the stream outlived the liveness check"
    finally:
        listening.close()
    assert time.monotonic() < deadline
    assert webmail.get("/api/accounts").status == 401
    assert bob.get("/api/accounts").status == 200, "bob is still let in"
    # Her App is closed just after her stream ends; bob's stays open. The round says how many it signed out once it
    # has closed her App, so its line comes after.
    while (open_apps := webmail.open_apps()) != 1 and time.monotonic() < deadline + 10:
        time.sleep(0.1)
    assert open_apps == 1, "her App was closed and bob's was not"
    while not signed_out(webmail) and time.monotonic() < deadline + 10:
        time.sleep(0.1)
    assert signed_out(webmail), "the front ended her"
    # While she is disabled she can't sign in; once she is let in again her App opens again over what she kept.
    assert webmail.sign_in(ADA).status == 401
    webmail.provider.enable(ADA)
    assert webmail.sign_in(ADA).status == 303
    assert webmail.get("/api/preferences").json["preferences"]["draft_ahead"] is True


def test_an_account_that_comes_back_with_another_address_is_refused(webmail):
    webmail.sign_in(ADA)
    webmail.sign_out()
    sub = webmail.provider.people[ADA].sub
    webmail.provider.change_email(sub, "ada.renamed@example.test")
    refused = webmail.sign_in("ada.renamed@example.test")
    assert refused.status == 403
    assert refused.json["login"] == "/auth/login"
    assert SESSION not in webmail.cookies
    assert webmail.get("/api/accounts").status == 401
    assert len(list((webmail.home / "people").iterdir())) == 1, "nothing is opened for the new address"
