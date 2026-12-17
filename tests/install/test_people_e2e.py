"""The install end to end, as its people use it (conftest.py says where it runs): the customer's admin makes people in
Stalwart through https://mail.example.test, mail reaches them over submission, and each signs in to
https://webmail.example.test as a browser does, through Caddy all the way (support/stalwart.py's SignIn on the
install's Stalwart): the webmail's /auth/login, its redirect followed to Stalwart's sign-in page, the headless sign-in
that page's script makes, and the way back to /auth/callback, whose session the browser keeps.

Then each reads only their own mail, one person's CSRF token is refused in another's session, someone the admin makes
later signs in and reads theirs, registration and the API key stay shut with people signed in, and Sign out ends the
session it is sent from and no other.

CI's install job runs this file on its own, after the perimeter's (tests/install/test_perimeter_install.py).
"""
import secrets
import time
from urllib.parse import urlencode, urlsplit

import pytest

import stalwart as sw

pytestmark = pytest.mark.install

MAIL = "mail.example.test"
CLIENT_ID = "mailmind-webmail"
SESSION = "__Host-mm_session"
# How long mail sent to a person may take to be listed in their webmail.
LISTED_WITHIN = 300


def signed_in(install, name, secret=None):
    """A browser of its own on the install, `name` signed in on it through Stalwart and come back with a session."""
    browser = install.browser()
    back = sw.SignIn(install.stalwart()).sign_in(browser, name, secret)
    assert getattr(back, "status", None) == 303, back
    assert SESSION in browser.cookies and browser.csrf, sorted(browser.cookies)
    return browser


def subjects(browser, name):
    """A sync of the person's mailbox asked for, as the page's refresh asks it, and the subjects their INBOX lists."""
    assert browser.post("/api/refresh", {}).status == 200
    r = browser.get("/api/messages?" + urlencode({"account": sw.address(name), "folder": "INBOX", "limit": 500}))
    assert r.status == 200, r
    return {item["subject"] for item in r.json["items"]}


def listed(browser, name, subject, deadline):
    while subject not in subjects(browser, name):
        assert time.monotonic() < deadline, f"{subject!r} wasn't listed for {name} within {LISTED_WITHIN} s"
        time.sleep(3)


def accounts(browser):
    r = browser.get("/api/accounts")
    assert r.status == 200, r
    return [account["email"] for account in r.json["accounts"]]


@pytest.fixture(scope="module")
def people(install):
    """ada and bob, made by the admin through Caddy, each sent a message of their own by the other over submission
    (465), and each signed in on a browser of their own: {name: (browser, the subject sent to them)}."""
    stalwart = install.stalwart()
    for name, (full_name, secret) in sw.PEOPLE.items():
        if stalwart.account_id(name) is None:
            stalwart.create_account(name, secret, full_name)
    for_ada, for_bob = f"Only for Ada {secrets.token_hex(4)}", f"Only for Bob {secrets.token_hex(4)}"
    stalwart.deliver("bob", "ada", for_ada)
    stalwart.deliver("ada", "bob", for_bob)
    return {"ada": (signed_in(install, "ada"), for_ada), "bob": (signed_in(install, "bob"), for_bob)}


@pytest.mark.timeout(LISTED_WITHIN + 120)       # beyond the suite's 300 s, as the wait alone may take that
def test_each_person_signs_in_through_stalwart_and_reads_only_their_own_mail(people):
    (ada, for_ada), (bob, for_bob) = people["ada"], people["bob"]
    assert accounts(ada) == [sw.address("ada")]
    assert accounts(bob) == [sw.address("bob")]
    deadline = time.monotonic() + LISTED_WITHIN
    listed(ada, "ada", for_ada, deadline)
    listed(bob, "bob", for_bob, deadline)
    assert for_bob not in subjects(ada, "ada")
    assert for_ada not in subjects(bob, "bob")
    # Nor can one ask for the other's mailbox by name.
    asked = ada.get("/api/messages?" + urlencode({"account": sw.address("bob"), "folder": "INBOX"}))
    assert asked.status != 200 or not asked.json["items"], asked


@pytest.mark.timeout(LISTED_WITHIN + 120)       # beyond the suite's 300 s, as the wait alone may take that
def test_a_person_archives_a_message_and_undoes_it(install, people):
    """Stalwart makes a mailbox an Archive only where provision.sh tells it to; without one this is refused. The undo
    comes once the move is on the server, where the message is found again by its Message-ID."""
    stalwart, (bob, _) = install.stalwart(), people["bob"]
    subject, deadline = f"To archive {secrets.token_hex(4)}", time.monotonic() + LISTED_WITHIN
    stalwart.deliver("ada", "bob", subject)
    listed(bob, "bob", subject, deadline)
    inbox = "/api/messages?" + urlencode({"account": sw.address("bob"), "folder": "INBOX", "limit": 500})
    one = next(item for item in bob.get(inbox).json["items"] if item["subject"] == subject)
    done = bob.post("/api/archive", {name: one[name] for name in ("key", "folder", "uid")})
    assert done.status == 200, done
    archive = "/api/messages?" + urlencode({"account": sw.address("bob"), "folder": "Archive", "limit": 500})
    while subject not in {item["subject"] for item in bob.get(archive).json["items"]}:
        assert time.monotonic() < deadline, f"{subject!r} never reached bob's Archive"
        time.sleep(1)
    assert subject not in subjects(bob, "bob")
    undone = bob.post("/api/undo", {})
    assert undone.status == 200, undone
    listed(bob, "bob", subject, deadline)


def test_one_person_s_csrf_token_is_refused_in_another_s_session(install, people):
    (ada, _), (bob, _) = people["ada"], people["bob"]
    assert ada.csrf != bob.csrf
    crossed = install.browser()
    crossed.cookies, crossed.csrf = dict(bob.cookies), ada.csrf
    assert crossed.post("/api/refresh", {}).status == 403
    # Bob's own token still works in his session.
    assert bob.post("/api/refresh", {}).status == 200


def test_without_a_session_the_api_answers_401_and_the_page_sends_to_sign_in(install):
    stranger = install.browser()
    answer = stranger.get("/api/accounts")
    assert answer.status == 401 and answer.json["type"] == "/problems/sign-in", answer
    page = stranger.navigate("/")
    assert page.status == 302 and page.headers["location"].startswith("/auth/login"), page


@pytest.mark.timeout(LISTED_WITHIN + 120)       # beyond the suite's 300 s, as the wait alone may take that
def test_a_person_the_admin_makes_later_signs_in_and_reads_their_mail(install, people):
    stalwart = install.stalwart()
    carol = f"carol{secrets.token_hex(3)}"
    secret = f"Granite-{secrets.token_hex(6)}-Harbour"
    stalwart.create_account(carol, secret, "Carol Example")
    subject = f"Welcome, Carol {secrets.token_hex(4)}"
    stalwart.deliver("ada", carol, subject)
    browser = signed_in(install, carol, secret)
    assert accounts(browser) == [sw.address(carol)]
    listed(browser, carol, subject, time.monotonic() + LISTED_WITHIN)


def test_registration_and_the_api_key_stay_shut_with_people_signed_in(install, people, api_key):
    for path, answer in install.register(MAIL):
        assert answer.status == 403, (path, answer)
    assert install.client_ids() == [CLIENT_ID]
    _, through_caddy, from_outside = install.api_key_asked(api_key)
    assert through_caddy.status in (401, 403), through_caddy
    assert from_outside.exit == 7, from_outside


def test_signing_out_ends_that_session_and_no_other(install, people):
    ada, _ = people["ada"]
    leaving = signed_in(install, "ada")
    kept = dict(leaving.cookies)
    out = leaving.sign_out()
    assert out.status == 303, out
    # On to Stalwart's own sign-out, by its public name.
    assert urlsplit(out.headers["location"]).netloc == MAIL, out.headers["location"]
    assert SESSION not in leaving.cookies
    # The session is ended, not only its cookie let go: sent again, it is refused.
    again = install.browser()
    again.cookies, again.csrf = kept, leaving.csrf
    assert again.get("/api/accounts").status == 401
    # Ada's other session goes on.
    assert accounts(ada) == [sw.address("ada")]
