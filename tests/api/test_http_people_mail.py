"""A webmail person's mail, against the served program in people mode with the install's mail server on fakes
(install_mail.served_with_mail): the fake IMAP and SMTP servers taking the token logins Stalwart's would.

Each person who signs in has their mailbox provisioned there and reads it with their own token: their INBOX and no one
else's. An access token the mail server no longer takes is refreshed and the login goes on, with no hold; a refresh the
provider refuses (`invalid_grant`) ends the sign-in: the person's sessions end, their App closes and nothing logs in to
their mailbox again until they sign in. A person sends through the mail server's SMTP with their own token too, refreshed
when the server no longer takes it, and never a password. A person adds no other account.

test_http_people_unsubscribe.py says what a person's App reaches beyond the mail server, and tests/stalwart/test_gates.py
holds the same against Stalwart itself.
"""
import email
import email.policy
from datetime import timedelta
from urllib.parse import urlencode

import pytest

import conftest
import install_mail
import problems
from contract import copy_of
from fictional_pdf import a_pdf
from install_mail import ADA, BOB, inbox, message, signed_in, subjects, synced

# core/crates/mm-accounts/src/directory.rs: what a webmail person adding an account is told.
ONLY_PROVISIONED = "this webmail reads only the mailbox you signed in with"


@pytest.fixture
def webmail(tiny_build, tmp_path_factory):
    with install_mail.served_with_mail(tiny_build, tmp_path_factory, conftest.NOW, conftest._home) as server:
        yield server


def health(browser, email):
    return next(a for a in browser.get("/api/account-health").json["accounts"] if a["account"] == email)


def password_logins(webmail):
    return [c for c in webmail.imap.commands if c["command"] == "LOGIN"]


def test_each_person_reads_only_their_own_inbox(webmail):
    webmail.imap.deliver(ADA, "INBOX", message(ADA, "For Ada alone"))
    webmail.imap.deliver(BOB, "INBOX", message(BOB, "For Bob alone"))
    ada = signed_in(webmail, ADA)
    bob = signed_in(webmail, BOB)
    synced(webmail, ada)
    synced(webmail, bob)
    assert subjects(ada, ADA) == ["For Ada alone"]
    assert subjects(bob, BOB) == ["For Bob alone"]
    # Neither's App knows the other's mailbox.
    assert [a["email"] for a in ada.get("/api/accounts").json["accounts"]] == [ADA]
    assert ada.folder(BOB) == []
    # Each logged in with their own token, by the mechanism asked first, and it opened their own mailbox.
    assert {(mechanism, named, opened) for mechanism, named, opened in webmail.imap.token_logins} == {
        ("OAUTHBEARER", ADA, ADA), ("OAUTHBEARER", BOB, BOB)}
    assert password_logins(webmail) == [], "no password login"
    assert health(ada, ADA)["healthy"] and health(bob, BOB)["healthy"]


def own_domain(browser, email, subject):
    """What a message opened says of its sender being at the person's own domain."""
    row = next(row for row in inbox(browser, email) if row["subject"] == subject)
    opened = browser.get("/api/message/body?" + urlencode(copy_of(row)))
    assert opened.status == 200, opened
    return opened.json["own_domain"]


def test_a_message_from_a_persons_own_domain_is_confirmed_on_the_mail_servers_word_alone(webmail):
    # The mail server signs its verdicts with the issuer's name, the fake provider's address here.
    received = "from mx.elsewhere.test by 127.0.0.1 (Stalwart SMTP) with ESMTPS id 1; Mon, 02 Nov 2026 09:00:00 +0000"
    verdict = "127.0.0.1; spf=none smtp.mailfrom=x@elsewhere.test; dmarc={} header.from={} policy.dmarc=none"
    sent = {
        "From the next desk": {},
        "From a colleague's phone": {"Received": received, "Authentication-Results": verdict.format("pass", "example.test")},
        "From someone posing": {"Received": received, "Authentication-Results": verdict.format("none", "example.test")},
        "From another server's word": {"Received": received,
                                       "Authentication-Results": verdict.format("pass", "example.test").replace("127.0.0.1", "mx.elsewhere.test")},
    }
    for subject, headers in sent.items():
        webmail.imap.deliver(ADA, "INBOX", message(ADA, subject, headers=headers))
    webmail.imap.deliver(ADA, "INBOX", message(ADA, "From outside", sender="lin@elsewhere.test"))
    ada = signed_in(webmail, ADA)
    synced(webmail, ada)
    assert {subject: own_domain(ada, ADA, subject) for subject in [*sent, "From outside"]} == {
        "From the next desk": "confirmed", "From a colleague's phone": "confirmed", "From someone posing": "unconfirmed",
        "From another server's word": None, "From outside": None}


def test_an_access_token_the_server_refuses_is_refreshed_and_the_login_goes_on(webmail):
    ada = signed_in(webmail, ADA)
    synced(webmail, ada)
    asked = webmail.provider.paths("POST").count("/auth/token")
    webmail.provider.expire_access(ADA)
    # The connection her sync kept ends, as one does once it has served its time, so the next sync logs in again.
    webmail.imap.end_connections(ADA)
    webmail.imap.deliver(ADA, "INBOX", message(ADA, "After the refresh"))
    synced(webmail, ada)
    assert subjects(ada, ADA) == ["After the refresh"]
    assert webmail.provider.paths("POST").count("/auth/token") == asked + 1, "the token was refreshed, once"
    refused = [named for _, named, opened in webmail.imap.token_logins if opened is None]
    assert refused == [ADA], "the old token was tried once and refused"
    assert health(ada, ADA)["healthy"], "no hold"
    assert ada.get("/api/accounts").status == 200, "she is still signed in"


def test_a_grant_the_provider_ends_signs_the_person_out_and_nothing_logs_in_for_them(webmail):
    ada = signed_in(webmail, ADA)
    bob = signed_in(webmail, BOB)
    synced(webmail, ada)
    assert webmail.open_apps() == 2
    webmail.provider.expire_tokens(ADA)         # her access and refresh tokens alike: the refresh is invalid_grant
    webmail.imap.end_connections(ADA)           # and the connection her sync kept ends, so the next sync logs in
    synced(webmail, ada)
    assert ada.get("/api/accounts").status == 401, "her sessions ended"
    assert webmail.open_apps() == 1, "her App closed; bob's didn't"
    tried = len(webmail.imap.token_logins)
    assert bob.get("/api/accounts").status == 200
    synced(webmail, bob)
    assert [named for _, named, _ in webmail.imap.token_logins[tried:]] == [BOB], "nothing logged in for her"
    # Signed in again, her mailbox is read again.
    webmail.imap.deliver(ADA, "INBOX", message(ADA, "Back again"))
    again = signed_in(webmail, ADA)
    synced(webmail, again)
    assert subjects(again, ADA) == ["Back again"]


def sent(webmail, browser, subject):
    """`subject` sent from Ada's page, and delivered by a pass of the outbox once the Undo Send window is over."""
    r = browser.post("/api/send", {"account": ADA, "mode": "new", "to": ["Lin Mori <lin@example.test>"],
                                   "subject": subject, "text": "The linen came in.", "idempotency_key": subject})
    assert r.status == 200, r
    webmail.clock.shift(timedelta(seconds=r.json["undo_seconds"] + 1))
    webmail.work("outbox")


def test_a_person_sends_with_their_own_token_refreshed_when_the_server_refuses_it(webmail):
    ada = signed_in(webmail, ADA)
    synced(webmail, ada)
    sent(webmail, ada, "Fabric order")
    assert [(m.user, m.mail_from, m.rcpts) for m in webmail.smtp.messages] == [
        (ADA, ADA, ["lin@example.test"])]
    assert email.message_from_bytes(webmail.smtp.messages[0].data)["Subject"] == "Fabric order"
    assert webmail.smtp.token_logins == [("OAUTHBEARER", ADA)]
    assert len(webmail.smtp.commands_for("AUTH")) == 1, "no password login"

    asked = webmail.provider.paths("POST").count("/auth/token")
    webmail.provider.expire_access(ADA)
    sent(webmail, ada, "Fabric order, again")
    assert [m.user for m in webmail.smtp.messages] == [ADA, ADA]
    assert webmail.provider.paths("POST").count("/auth/token") == asked + 1, "the token was refreshed, once"
    assert [who for _, who in webmail.smtp.token_logins] == [ADA, None, ADA], "the old token tried once, refused"
    assert len(webmail.smtp.commands_for("AUTH")) == len(webmail.smtp.token_logins), "no password login"


def test_a_new_certificate_at_the_install_s_mail_server_cuts_no_one_off(webmail):
    # Stalwart makes itself a certificate at each start when it has none of Let's Encrypt's, and a nightly backup stops
    # and starts it: the install's own mail server, on loopback, is not pinned, so each person reads and sends on.
    ada = signed_in(webmail, ADA)
    synced(webmail, ada)
    sent(webmail, ada, "Before the restart")
    webmail.imap.new_certificate()
    webmail.smtp.new_certificate()
    webmail.imap.end_connections()
    webmail.imap.deliver(ADA, "INBOX", message(ADA, "After the restart"))
    synced(webmail, ada)
    assert subjects(ada, ADA) == ["After the restart"]
    assert health(ada, ADA)["healthy"], health(ada, ADA)
    sent(webmail, ada, "After the restart, sent")
    assert [email.message_from_bytes(m.data)["Subject"] for m in webmail.smtp.messages] == [
        "Before the restart", "After the restart, sent"]


def test_a_person_adds_no_other_account(webmail):
    ada = signed_in(webmail, ADA)
    asked = {"email": "other@example.test", "type": "imap", "host": "127.0.0.1", "port": webmail.imap.port,
             "starttls": False, "credential": {"style": "keychain", "value": "a-password-0000"}}
    r = ada.post("/api/accounts/add", asked)
    assert (r.status, r.json) == (400, problems.refused(ONLY_PROVISIONED))
    assert [a["email"] for a in ada.get("/api/accounts").json["accounts"]] == [ADA]
    assert password_logins(webmail) == [], "nothing tried the other account"


def test_a_persons_pdf_previews_as_its_pages_drawn(webmail):
    """A person's App starts no program of the world's (`PersonOutside`); what draws a PDF is the server started again
    by itself, so a person's PDF previews as anyone's does."""
    sent = email.message_from_bytes(message(ADA, "The invoice"), policy=email.policy.default)
    sent.add_attachment(a_pdf(pages=2), maintype="application", subtype="pdf", filename="invoice.pdf")
    webmail.imap.deliver(ADA, "INBOX", bytes(sent))
    ada = signed_in(webmail, ADA)
    synced(webmail, ada)
    [item] = inbox(ada, ADA)
    copy = {"key": item["key"], "folder": "INBOX", "uid": item["uid"]}
    [part] = ada.get("/api/message/body?" + urlencode(copy)).json["attachments"]
    r = ada.get("/api/message/attachment/preview.html?" + urlencode({**copy, "part_id": part["part_id"]}))
    assert r.status == 200, r
    body = r.body.decode()
    assert body.count('<img alt="Page ') == 2 and "data:image/png;base64," in body
