"""A webmail install's mail server on fakes, for the suites that run the served program in people mode
(served.served_people): the fake IMAP and SMTP servers on loopback, TLS from the first byte as on 993 and 465, taking
the token logins Stalwart's own would, by whom the fake provider gave each token to (fakes/oidc_server.py's `holder`).

`served_with_mail` starts them, gives each of PEOPLE a mailbox, and starts the program with MAILMIND_MAIL_HOST and its
ports naming them; the program is yielded with `.imap` and `.smtp` set. The rest are what a test does with it: sign a
person in on a browser of their own, sync, and read their INBOX.
"""
import contextlib
import email.utils
from email.message import EmailMessage
from urllib.parse import urlencode

import served
from app_client import AppClient

ADA = "ada@example.test"
BOB = "bob@example.test"
PEOPLE = (ADA, BOB)


@contextlib.contextmanager
def served_with_mail(dist, tmp_path_factory, now, guarded):
    from fakes.imap_server import FakeIMAPServer
    from fakes.smtp_server import FakeSMTPServer
    provider = {}

    def holder(token):
        return provider["it"].holder(token)

    with FakeIMAPServer(implicit_tls=True, tokens=holder) as imap, \
            FakeSMTPServer(implicit_tls=True, tokens=holder) as smtp:
        for person in PEOPLE:
            imap.add_account(person, password=None)
        mail = {"MAILMIND_MAIL_HOST": "127.0.0.1", "MAILMIND_MAIL_IMAP_PORT": str(imap.port),
                "MAILMIND_MAIL_SMTP_PORT": str(smtp.port)}
        with served.served_people(dist, tmp_path_factory, now, guarded, extra=mail) as server:
            provider["it"] = server.provider
            server.imap, server.smtp = imap, smtp
            yield server


def message(to, subject, sender="lin@example.test", headers=None):
    """A plain message for `to`, its bytes, with `headers` added."""
    m = EmailMessage()
    m["From"] = sender
    m["To"] = to
    m["Subject"] = subject
    m["Date"] = "Mon, 02 Nov 2026 09:00:00 +0000"
    m["Message-ID"] = email.utils.make_msgid(domain="example.test")
    for name, value in (headers or {}).items():
        m[name] = value
    m.set_content(f"{subject}, for {to}.")
    return bytes(m)


def signed_in(server, email):
    """A browser of its own on the install, `email` signed in on it."""
    browser = AppClient(server.port)
    back = browser.sign_in(server.provider, email)
    assert back.status == 303, back
    return browser


def synced(server, browser):
    """A sync of the person's mailbox, as the page's refresh sets one going, waited out. The program runs no workers
    in people mode, so nothing else syncs."""
    assert browser.post("/api/refresh", {}).json["ok"]
    server.settle()


def inbox(browser, email):
    """The person's INBOX, as the page lists it."""
    r = browser.get("/api/messages?" + urlencode({"account": email, "folder": "INBOX", "limit": 500}))
    assert r.status == 200, r
    return r.json["items"]


def subjects(browser, email):
    return sorted(item["subject"] for item in inbox(browser, email))
