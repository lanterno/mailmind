"""Reconcile (core/crates/mm-server/src/reconcile.rs) against the real Stalwart `just test-stalwart` starts: the served
program in people mode signs people in through that Stalwart, and lists its directory with the read-only API key
provision.sh made, as an install does. A person deleted from Stalwart is marked absent by one run and removed by the
next on a later day, their App closed and their session ended, nobody else's; a disabled person's App is closed and their folder kept.

Each test makes a person of its own to delete or disable, so the harness's ada and bob stay as they are for the rest.
"""
import secrets
from datetime import datetime, timedelta, timezone
from urllib.parse import urlsplit

import pytest

import conftest
import served
import stalwart as sw
from app_client import NAVIGATION, AppClient

pytestmark = pytest.mark.stalwart


@pytest.fixture(autouse=True)
def _keychain_shared_with_the_server(tmp_path_factory, monkeypatch):
    served.share_keychain(tmp_path_factory, monkeypatch)


@pytest.fixture
def webmail(stalwart, tiny_build, tmp_path_factory, fake_keychain):
    """The served program in people mode, signing people in through the harness's Stalwart and listing its directory
    with the API key. Its clock is frozen at the real time it starts, since Stalwart's tokens are dated by it."""
    fake_keychain.add("stalwart-api-key", stalwart.api_key(), replace=True)
    extra = {"MAILMIND_SIGN_IN_ISSUER": sw.ISSUER, "MAILMIND_SIGN_IN_VIA": stalwart.url,
             "MAILMIND_SIGN_IN_CLIENT": sw.CLIENT_ID, "MAILMIND_MAIL_HOST": "127.0.0.1",
             "MAILMIND_MAIL_IMAP_PORT": str(stalwart.imap_port), "MAILMIND_MAIL_SMTP_PORT": str(stalwart.smtp_port)}
    now = datetime.now(timezone.utc).replace(microsecond=0)
    with served.served_people(tiny_build, tmp_path_factory, now, conftest._home, extra=extra,
                              client_secret=stalwart.client_secret()) as server:
        yield server


def signed_in(webmail, stalwart, name, secret):
    """A browser of its own, `name` signed in on it through Stalwart: /auth/login, Stalwart's headless sign-in for the
    authorization request it was sent to, and the way back to the server with the code."""
    browser = AppClient(webmail.port)
    login = browser.navigate("/auth/login")
    assert login.status == 302, login
    authorize = urlsplit(login.headers["location"])
    assert f"{authorize.scheme}://{authorize.netloc}" == sw.ISSUER
    status, said = sw.post_json(stalwart.url + "/api/auth", {
        "type": "authCode", "accountName": sw.address(name), "accountSecret": secret, "query": authorize.query})
    assert status == 200, (status, said)
    if said.get("type") == "consentRequired":
        status, said = sw.post_json(stalwart.url + "/api/auth", {
            "type": "authConsent", "token": said["token"], "query": authorize.query, "consent": True})
        assert status == 200, (status, said)
    assert said.get("type") == "authenticated", said
    back = urlsplit(said["location"])
    assert f"{back.scheme}://{back.netloc}{back.path}" == sw.REDIRECT_URI
    returned = browser.get(f"{back.path}?{back.query}", headers={"X-CSRF-Token": None, **NAVIGATION,
                                                                "Sec-Fetch-Site": "same-site"})
    assert returned.status == 303, returned
    return browser


def new_person(stalwart, prefix):
    name, secret = f"{prefix}{secrets.token_hex(3)}", f"Granite-{secrets.token_hex(6)}-Harbour"
    stalwart.create_account(name, secret)
    return name, secret


def into_the_next_day(webmail, *browsers):
    """The server's clock moved on to the next day, UTC, a few hours at a time, each of `browsers` asking the server at
    each step, so its session is never idle long enough to end."""
    day = webmail.clock.now.date()
    while webmail.clock.now.date() == day:
        webmail.clock.shift(timedelta(hours=4))
        for browser in browsers:
            assert browser.get("/api/accounts").status == 200


def tombstones(webmail):
    return sorted((webmail.home / "people").glob("*/removed"))


def test_a_person_deleted_from_stalwart_is_removed_after_two_runs_and_nobody_else(stalwart, webmail):
    name, secret = new_person(stalwart, "gone")
    ada = signed_in(webmail, stalwart, "ada", sw.password("ada"))
    gone = signed_in(webmail, stalwart, name, secret)
    assert webmail.open_apps() == 2

    as_is = webmail.reconcile()
    assert as_is["refused"] is None, as_is
    assert (as_is["known"], as_is["absent"], as_is["removed"]) == (2, 0, 0)

    stalwart.delete_account(name)
    once = webmail.reconcile()
    assert once["refused"] is None, once
    assert (once["absent"], once["removed"]) == (1, 0)
    assert webmail.open_apps() == 2, "one absence closes nothing"
    assert gone.get("/api/accounts").status == 200
    assert not tombstones(webmail)
    again = webmail.reconcile(start=True)
    assert (again["refused"], again["removed"]) == (None, 0), "a second absence on the same day removes no one"

    into_the_next_day(webmail, ada, gone)
    twice = webmail.reconcile()
    assert twice["refused"] is None, twice
    assert twice["removed"] == 1
    assert webmail.open_apps() == 1
    assert gone.get("/api/accounts").status == 401, "their session ended with their App"
    assert ada.get("/api/accounts").status == 200
    removed = tombstones(webmail)
    assert len(removed) == 1
    # The folder stays until its days are up: the start's run never deletes it, and a nightly one not yet.
    assert webmail.reconcile(start=True)["deleted"] == 0
    assert webmail.reconcile()["deleted"] == 0
    assert removed[0].parent.joinpath("mailmind.db").is_file()


def test_a_person_disabled_in_stalwart_has_their_app_closed_and_their_folder_kept(stalwart, webmail):
    name, secret = new_person(stalwart, "off")
    try:
        ada = signed_in(webmail, stalwart, "ada", sw.password("ada"))
        off = signed_in(webmail, stalwart, name, secret)
        assert webmail.open_apps() == 2
        stalwart.set_disabled(name, True)
        done = webmail.reconcile()
        assert done["refused"] is None, done
        assert (done["disabled"], done["absent"], done["removed"]) == (1, 0, 0)
        assert webmail.open_apps() == 1
        assert off.get("/api/accounts").status == 401
        assert ada.get("/api/accounts").status == 200
        assert not tombstones(webmail)
        assert len(list((webmail.home / "people").glob("*/mailmind.db"))) == 2
    finally:
        stalwart.delete_account(name)
