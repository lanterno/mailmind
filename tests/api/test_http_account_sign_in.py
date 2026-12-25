"""Signing in to an account with its provider, over HTTP (/api/accounts/sign-in), at a stand-in for Microsoft's
(fakes/microsoft_sign_in.py): the browser goes to its page and comes back to a port of the app's, the account is saved once
its mailbox has let the person in, and from then on it reads and sends by a token the app renews by itself. What the port
answers a browser is core/crates/mm-oauth/tests/installed.rs's, and what is said of each trouble
core/crates/mm-accounts/tests/signed_in.rs's."""
import json
import time
import urllib.error
import urllib.request
from datetime import timedelta

import pytest

import guard
import problems
from fixtures import world as w

DEE = "dee@outlook.com"
ITEM = f"sign-in:{DEE}"
WAITED = 20


@pytest.fixture
def mailbox(world):
    """Dee's mailbox at the provider's servers, with one message."""
    world.server.add_account(DEE, password="no password opens it")
    world.server.deliver(DEE, "INBOX", w.variant("ada-inbox-03-newsletter.eml", Message_ID="<dee-1@example.test>", To=DEE))
    return world


def begin(app, email=DEE):
    r = app.post("/api/accounts/sign-in", {"with": "microsoft", "email": email})
    assert r.status == 200, r.json
    return r.json


def browse(url):
    """The browser goes to the sign-in's page, which sends it back to the app's port: the page it ends at."""
    with urllib.request.urlopen(url, timeout=WAITED) as page:
        return page.read().decode()


def stands(app, id):
    return app.get(f"/api/accounts/sign-in?id={id}")


def ended(app, id):
    """How the sign-in stands once it is over."""
    until = time.monotonic() + WAITED
    while (r := stands(app, id)).json["state"] in ("waiting", "checking"):
        assert time.monotonic() < until, r.json
        time.sleep(0.05)
    return r.json


def sign_in(app, email=DEE):
    begun = begin(app, email)
    browse(begun["url"])
    return ended(app, begun["id"])


def test_an_account_signed_in_to_is_saved_reads_and_sends_with_no_password(app, microsoft, mailbox):
    begun = begin(app)
    assert stands(app, begun["id"]).json == {"ok": True, "state": "waiting", "account": None, "says": None, "link": None}
    assert "You’re signed in." in browse(begun["url"])
    assert microsoft.asked[0]["login_hint"] == DEE
    done = ended(app, begun["id"])
    assert (done["state"], done["says"], done["account"]["email"]) == ("done", None, DEE)
    assert done["account"]["credential"] == {"style": "signed_in", "set": True, "with": "microsoft"}
    app.work("sync", DEE, "INBOX")
    assert [row["subject"] for row in app.folder(DEE)] == ["This week: five new patterns"]
    sent = app.post("/api/accounts/test", {"email": DEE})
    assert sent.json["connect"], sent.json
    assert {login[0] for login in mailbox.server.token_logins} == {"OAUTHBEARER"}
    # The file names the sign-in, and only the Keychain holds what renews it.
    [entry] = [a for a in json.loads((mailbox.dir / "mailmind.config.json").read_text())["accounts"] if a["email"] == DEE]
    assert entry["credential"] == {"signed_in": "microsoft"}
    assert guard.KEYCHAIN.find(ITEM)


def test_a_token_at_its_end_is_renewed_and_nobody_is_asked(app, microsoft, mailbox):
    assert sign_in(app)["state"] == "done"
    microsoft.expire_access()
    app.clock.shift(timedelta(minutes=59))
    app.work("sync", DEE, "INBOX")
    assert microsoft.grants == ["authorization_code", "refresh_token"]
    with app.stopped():
        pass
    app.work("sync", DEE, "INBOX")
    assert microsoft.grants == ["authorization_code", "refresh_token", "refresh_token"], "the next start goes on from there"


def test_a_sign_in_that_ended_says_so_and_another_has_the_mail_come_again(app, microsoft, mailbox):
    sign_in(app)
    microsoft.end(DEE)
    said = app.post("/api/accounts/test", {"email": DEE}).json
    assert (said["connect"], said["error"]) == (False, "sign in needed")
    assert "Sign in again" in said["says"]
    done = sign_in(app)
    assert done["state"] == "done"
    assert app.post("/api/accounts/test", {"email": DEE}).json["connect"]
    assert len([a for a in app.get("/api/accounts").json["accounts"] if a["email"] == DEE]) == 1


def test_signing_in_again_with_the_address_written_otherwise_is_the_same_account(app, microsoft, mailbox):
    sign_in(app)
    microsoft.end(DEE)
    again = sign_in(app, "Dee@Outlook.com")
    assert (again["state"], again["account"]["email"]) == ("done", DEE), again
    app.clock.shift(timedelta(hours=2))                     # past the first token's end: what was kept renews it
    assert app.post("/api/accounts/test", {"email": DEE}).json["connect"]
    assert guard.KEYCHAIN.find("sign-in:Dee@Outlook.com") is None


def test_signing_in_as_someone_else_saves_nothing(app, microsoft, mailbox):
    microsoft.person = "someone.else@outlook.com"
    failed = sign_in(app)
    assert (failed["state"], failed["account"]) == ("failed", None)
    assert "with this address" in failed["says"] and failed["link"]["url"].startswith("https://support.microsoft.com/")
    assert DEE not in [a["email"] for a in app.get("/api/accounts").json["accounts"]]
    assert guard.KEYCHAIN.find(ITEM) is None


def test_a_person_who_says_no_is_told_they_didnt_sign_in(app, microsoft, mailbox):
    microsoft.says = "access_denied"
    failed = sign_in(app)
    assert failed["state"] == "failed" and failed["says"].startswith("You didn't sign in")
    assert microsoft.grants == []


def test_the_token_goes_to_no_server_a_request_names(app, microsoft, mailbox):
    sign_in(app)
    before = (mailbox.dir / "mailmind.config.json").read_text()
    r = app.post("/api/accounts/edit", {"email": DEE, "host": "mail.example.test"})
    refused = "this account signs in with its provider: its mail servers can't be changed"
    assert (r.status, r.json) == (400, problems.refused(refused))
    assert (mailbox.dir / "mailmind.config.json").read_text() == before


def test_removing_the_account_takes_what_the_sign_in_left(app, microsoft, mailbox):
    sign_in(app)
    assert app.post("/api/accounts/delete", {"email": DEE}).status == 200
    assert guard.KEYCHAIN.find(ITEM) is None and guard.KEYCHAIN.find(ITEM + "=part2") is None


def test_one_sign_in_is_under_way_at_a_time_and_one_given_up_is_over(app, microsoft, mailbox):
    first, second = begin(app), begin(app)
    assert stands(app, first["id"]).status == 404
    assert stands(app, second["id"]).json["state"] == "waiting"
    for _ in range(2):
        assert app.post("/api/accounts/sign-in/end", {"id": second["id"]}).json == {"ok": True}
    assert stands(app, second["id"]).status == 404
    until = time.monotonic() + WAITED
    while True:                                     # the port closes, and its page leads nowhere
        try:
            urllib.request.urlopen(second["url"], timeout=WAITED)
        except (urllib.error.URLError, ConnectionError):
            break
        assert time.monotonic() < until


@pytest.mark.parametrize("asked", [{"with": "microsoft"}, {"with": "elsewhere", "email": DEE}, {"email": DEE}])
def test_a_sign_in_names_a_provider_and_an_address(app, microsoft, asked):
    r = app.post("/api/accounts/sign-in", asked)
    assert (r.status, r.json) == (400, problems.BAD_REQUEST)


def test_an_address_that_is_none_is_refused(app, microsoft):
    r = app.post("/api/accounts/sign-in", {"with": "microsoft", "email": "dee"})
    assert (r.status, r.json) == (400, problems.refused("a valid email is required"))


def test_the_preset_offers_the_sign_in_only_where_the_app_has_one(app, microsoft):
    found = app.get(f"/api/accounts/preset?email={DEE}").json
    assert (found["supported"], found["sign_in"], found["settings"]["host"]) == (True, "microsoft", "outlook.office365.com")


def test_an_app_with_no_registration_begins_none(app):
    r = app.post("/api/accounts/sign-in", {"with": "microsoft", "email": DEE})
    assert (r.status, r.json) == (400, problems.refused("MailMind can't sign in with Microsoft yet"))
