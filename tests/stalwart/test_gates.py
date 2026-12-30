"""People mode on the real Stalwart `just test-stalwart` starts: the served program (support/served.py's, in people mode)
signs people in through Stalwart and reads their mail from it, as a webmail install does. Its back channel
(MAILMIND_SIGN_IN_VIA) is Stalwart's published HTTP port, its mail host 127.0.0.1 with the published IMAP and
submission ports, where the loopback pin takes Stalwart's self-signed certificate; its issuer is Stalwart's own name.

What it proves: a person the admin makes signs in and reads the mail sent to them; one the admin disables is signed out
and refused; each person reads only their own mail; and a message from their own domain is confirmed only when someone
signed in sent it, whatever one from outside says of itself. tests/api/test_http_people_mail.py holds the same on fakes.

The served program's clock is frozen, as the suites' always is, at the time each test sets it to: Stalwart's tokens are
dated by the real one. It runs no workers, so a sync is the page's refresh, asked again until the mail is there.
"""
import imaplib
import secrets
import smtplib
import time
from datetime import datetime, timezone
from urllib.parse import urlencode

import pytest

import conftest
import served
import stalwart as sw
from app_client import AppClient
from contract import copy_of

pytestmark = pytest.mark.stalwart

# How long mail sent to a person may take to be listed in their webmail, and the front's liveness check to sign out a
# person Stalwart disabled (mm-server, front.rs: LIVENESS_EVERY, 60 s, and a margin).
LISTED_WITHIN = 300
SIGNED_OUT_WITHIN = 90


@pytest.fixture(autouse=True)
def _keychain_shared_with_the_server(tmp_path_factory, monkeypatch):
    served.share_keychain(tmp_path_factory, monkeypatch)


@pytest.fixture
def webmail(stalwart, tiny_build, tmp_path_factory):
    mail = {"MAILMIND_MAIL_HOST": "127.0.0.1", "MAILMIND_MAIL_IMAP_PORT": str(stalwart.imap_port),
            "MAILMIND_MAIL_SMTP_PORT": str(stalwart.smtp_port)}
    with served.served_install(tiny_build, tmp_path_factory, now(), conftest._home, sw.SignIn(stalwart), stalwart.url,
                               stalwart.client_secret(), extra=mail) as server:
        yield server


def now():
    return datetime.now(timezone.utc)


def new_person(stalwart, prefix):
    """A person the admin makes by JMAP, of this test's own: (name, password)."""
    name = f"{prefix}{secrets.token_hex(3)}"
    secret = f"Granite-{secrets.token_hex(6)}-Harbour"
    stalwart.create_account(name, secret, f"{prefix.title()} Example")
    return name, secret


def signed_in(webmail, name, secret=None):
    """A browser of its own on the install, `name` signed in on it through Stalwart, the server's clock at the time."""
    webmail.clock.move_to(now())
    browser = AppClient(webmail.port)
    back = webmail.provider.sign_in(browser, name, secret)
    assert getattr(back, "status", None) == 303, back
    return browser


def subjects(webmail, browser, name):
    """A sync of the person's mailbox, waited out, and the subjects their INBOX lists."""
    webmail.clock.move_to(now())
    assert browser.post("/api/refresh", {}).json["ok"]
    webmail.settle()
    return {row["subject"] for row in browser.folder(sw.address(name))}


def listed(webmail, browser, name, subject, seconds=LISTED_WITHIN):
    deadline = time.monotonic() + seconds
    while subject not in subjects(webmail, browser, name):
        assert time.monotonic() < deadline, f"{subject!r} wasn't listed within {seconds} s"
        time.sleep(2)


@pytest.mark.timeout(LISTED_WITHIN + 120)       # beyond the suite's 300 s, as the wait alone may take that
def test_a_person_the_admin_makes_signs_in_and_reads_the_mail_sent_to_them(stalwart, webmail):
    carol, secret = new_person(stalwart, "carol")
    subject = f"Welcome, Carol {secrets.token_hex(4)}"
    stalwart.deliver("ada", carol, subject)
    browser = signed_in(webmail, carol, secret)
    assert [a["email"] for a in browser.get("/api/accounts").json["accounts"]] == [sw.address(carol)]
    listed(webmail, browser, carol, subject)
    health = browser.get("/api/account-health").json["accounts"]
    assert [(a["account"], a["healthy"]) for a in health] == [(sw.address(carol), True)]


def test_a_person_the_admin_disables_is_signed_out_and_refused(stalwart, webmail):
    carol, secret = new_person(stalwart, "carol")
    browser = signed_in(webmail, carol, secret)
    subjects(webmail, browser, carol)
    assert webmail.open_apps() == 1
    # A token of her own, taken before, to ask IMAP with once she is disabled.
    token = stalwart.sign_in(carol, secret)["access_token"]
    stalwart.set_disabled(carol, True)
    deadline = time.monotonic() + SIGNED_OUT_WITHIN
    while browser.get("/api/accounts").status != 401:
        assert time.monotonic() < deadline, f"she was still signed in {SIGNED_OUT_WITHIN} s on"
        time.sleep(2)
    while webmail.open_apps() != 0:
        assert time.monotonic() < deadline + 10, "her App stayed open"
        time.sleep(0.5)
    # She can't sign in again, and IMAP refuses her token.
    webmail.clock.move_to(now())
    again = AppClient(webmail.port)
    refused = webmail.provider.sign_in(again, carol, secret)
    assert refused == (200, {"type": "failure"}), refused      # Stalwart's answer to a disabled person's sign-in
    assert again.get("/api/accounts").status == 401
    with pytest.raises(imaplib.IMAP4.error):        # Stalwart closes the connection: IMAP4.abort
        stalwart.imap().authenticate("OAUTHBEARER", lambda _: sw.sasl_oauthbearer(sw.address(carol), token).encode())


@pytest.mark.timeout(LISTED_WITHIN + 120)       # beyond the suite's 300 s, as the wait alone may take that
def test_ada_and_bob_each_read_only_their_own_mail(stalwart, webmail):
    for_ada, for_bob = f"Only for Ada {secrets.token_hex(4)}", f"Only for Bob {secrets.token_hex(4)}"
    stalwart.deliver("bob", "ada", for_ada)
    stalwart.deliver("ada", "bob", for_bob)
    ada, bob = signed_in(webmail, "ada"), signed_in(webmail, "bob")
    listed(webmail, ada, "ada", for_ada)
    listed(webmail, bob, "bob", for_bob)
    assert for_bob not in subjects(webmail, ada, "ada")
    assert for_ada not in subjects(webmail, bob, "bob")
    assert [a["email"] for a in ada.get("/api/accounts").json["accounts"]] == [sw.address("ada")]
    assert [a["email"] for a in bob.get("/api/accounts").json["accounts"]] == [sw.address("bob")]


def bring(stalwart, to, subject, top=""):
    """A message from outside that says it is ada's, brought to the mail server as another server would, with the header
    lines `top` above its own."""
    raw = (f"{top}From: Ada Example <{sw.address('ada')}>\r\nTo: {sw.address(to)}\r\nSubject: {subject}\r\n"
           f"Message-ID: <{secrets.token_hex(8)}@elsewhere.example.test>\r\n\r\nPlease pay this today.\r\n")
    with smtplib.SMTP("127.0.0.1", stalwart.mx_port, "mx.elsewhere.example.test", timeout=30) as s:
        s.sendmail("x@elsewhere.example.test", [sw.address(to)], raw)


@pytest.mark.timeout(LISTED_WITHIN + 120)       # beyond the suite's 300 s, as the wait alone may take that
def test_a_colleagues_message_is_confirmed_and_one_posing_as_theirs_is_not(stalwart, webmail):
    carol, secret = new_person(stalwart, "carol")
    # The verdict Stalwart would write, had it passed: it keeps the sender's, and writes its own above it.
    passed = (f"Authentication-Results: {sw.ISSUER.removeprefix('https://')}; dkim=pass header.d={sw.DOMAIN};\r\n"
              f"\tdmarc=pass header.from={sw.DOMAIN} policy.dmarc=none\r\n")
    stalwart.deliver("ada", carol, "From ada")
    bring(stalwart, carol, "Posing")
    bring(stalwart, carol, "Posing with a verdict of its own", passed)
    browser = signed_in(webmail, carol, secret)
    # The names here are no one's, so Stalwart may find the two from outside in her Junk: they are read where they are.
    said, deadline = {}, time.monotonic() + LISTED_WITHIN
    while len(said) < 3:
        assert time.monotonic() < deadline, f"only {sorted(said)} were listed within {LISTED_WITHIN} s"
        time.sleep(2)
        subjects(webmail, browser, carol)
        for folder in ("INBOX", "Junk Mail"):
            for row in browser.folder(sw.address(carol), folder):
                opened = browser.get("/api/message/body?" + urlencode(copy_of(row)))
                assert opened.status == 200, opened
                said[row["subject"]] = opened.json["own_domain"]
    assert said == {"From ada": "confirmed", "Posing": "unconfirmed", "Posing with a verdict of its own": "unconfirmed"}
