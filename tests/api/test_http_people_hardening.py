"""People mode's hardening, as a review of it found it, against the served program in people mode
(served.served_people, and install_mail.served_with_mail where a person needs mail): what one person holds never
reaches another's session (a message, an export, a cleanup's confirm token, a bulk command's plan), a person chooses no
credential and tries no server of their own, the install's own variables never reach a person's App, a session id
planted before a sign-in is never the signed-in one, and the admin routes take only Stalwart's built-in Admin role,
and only from someone it hasn't disabled.

core/crates/mm-server/tests/people_hardening.rs pins the rest of the review in process: the hosts a person's App
refuses, a session's idle time and lifetime, the rate limits on the sign-in and on an admin's changes. The other
test_http_people*.py, test_http_sign_in.py and test_http_admin.py hold what they say.
"""
import io
import random
import zipfile
from datetime import timedelta
from email import message_from_bytes, policy
from urllib.parse import urlencode

import pytest

import conftest
import guard
import install_mail
import problems
import served
from app_client import AppClient
from fakes import anthropic_api as fa
from fakes.oidc_server import FakeOIDC
from install_mail import ADA, BOB, inbox, message, signed_in, synced

SESSION = "__Host-mm_session"
LOOM = "news@loom.example.test"
MAILTO = "<mailto:unsubscribe@loom.example.test?subject=unsubscribe>"
FROM_LIN = "from:lin@example.test in:INBOX"
# core/crates/mm-accounts: what a webmail person is told of an account of their own, and of their mailbox's sign-in.
ONLY_PROVISIONED = "this webmail reads only the mailbox you signed in with"
PROVISIONED_REFUSED = "this mailbox is the install's: its server and sign-in can't be changed"
# mm-server, routes/admin.rs: CACHED, how long what the directory said of who is an admin is kept, in seconds.
ADMIN_CACHED = 60
# mm-server, routes/export.rs: CHUNK, how much of a download is read at a time.
CHUNK = 262_144


@pytest.fixture
def webmail(tiny_build, tmp_path_factory):
    with install_mail.served_with_mail(tiny_build, tmp_path_factory, conftest.NOW, conftest._home) as server:
        yield server


@pytest.fixture
def install(tiny_build, tmp_path_factory):
    """The install with no mail server of its own, its directory listed with the read-only API key, sealed as
    install.sh seals it."""
    guard.KEYCHAIN.add("stalwart-api-key", FakeOIDC.API_KEY, replace=True)
    with served.served_people(tiny_build, tmp_path_factory, conftest.NOW, conftest._home) as server:
        yield server


def delivered(webmail, browsers, subject, sender="lin@example.test", headers=None, raw=None):
    """A message for each of `browsers`' people ({email: browser}), synced into each one's App: its copy in each INBOX,
    as a request names one, opened so its body is stored. `raw` ({email: bytes}) gives a person's message whole."""
    copies = {}
    for email, browser in browsers.items():
        given = (raw or {}).get(email) or message(email, subject, sender=sender, headers=headers)
        webmail.imap.deliver(email, "INBOX", given)
        synced(webmail, browser)
        item = next(i for i in inbox(browser, email) if i["subject"] == subject)
        copies[email] = {"key": item["key"], "account": email, "folder": "INBOX", "uid": item["uid"]}
        assert browser.get("/api/message/body?" + urlencode(copies[email])).status == 200
    return copies


# ── what one person holds, another never reaches ───────────────────────────────────────────────────────────────────

def test_a_message_of_one_persons_is_never_read_in_anothers_session(webmail):
    ada, bob = signed_in(webmail, ADA), signed_in(webmail, BOB)
    copy = delivered(webmail, {ADA: ada}, "For Ada alone")[ADA]
    assert ada.get("/api/message/body?" + urlencode(copy)).status == 200
    # Bob names her copy exactly as her page does: his App has no such message.
    assert bob.get("/api/message/body?" + urlencode(copy)).status == 404
    assert bob.get("/api/message/body?" + urlencode({**copy, "account": BOB})).status == 404
    assert inbox(bob, BOB) == [] and inbox(bob, ADA) == []


def test_an_export_holds_the_persons_own_mail_alone_and_leaves_nothing_behind(webmail):
    ada, bob = signed_in(webmail, ADA), signed_in(webmail, BOB)
    delivered(webmail, {ADA: ada}, "For Ada alone")
    delivered(webmail, {BOB: bob}, "For Bob alone")
    plan = ada.get("/api/export/plan").json
    assert [(g["account"], g["messages"]) for g in plan["groups"]] == [(ADA, 1)]
    archive = ada.get("/api/export/archive?format=eml")
    assert archive.status == 200, archive
    with zipfile.ZipFile(io.BytesIO(archive.body)) as zipped:
        held = b"".join(zipped.read(name) for name in zipped.namelist())
    assert b"For Ada alone" in held and b"Bob" not in held
    # No snapshot of a person's database, whose key is the install's to derive.
    assert ada.get("/api/export").status == 400
    # The archive was made in her folder and went as its last chunk was read, before the answer was whole: nothing of
    # it stays in anyone's, with no waiting.
    assert list((webmail.home / "people").rglob("mm-export-*")) == []


def test_an_export_of_many_chunks_leaves_nothing_behind_once_it_is_whole(webmail):
    ada = signed_in(webmail, ADA)
    big = message_from_bytes(message(ADA, "The scans"), policy=policy.default)
    # Bytes that don't compress: the zip is more than one of the chunks a download is read in (routes/export.rs).
    big.add_attachment(random.Random(7).randbytes(3 * CHUNK), maintype="application", subtype="octet-stream",
                       filename="scans.bin")
    delivered(webmail, {ADA: ada}, "The scans", raw={ADA: bytes(big)})
    archive = ada.get("/api/export/archive?format=eml")
    assert archive.status == 200 and len(archive.body) > 2 * CHUNK, archive
    # Its folder went as its last chunk was read, before the answer was whole.
    assert list((webmail.home / "people").rglob("mm-export-*")) == []


def test_a_cleanup_token_one_person_was_given_sends_nothing_for_another(webmail):
    ada, bob = signed_in(webmail, ADA), signed_in(webmail, BOB)
    delivered(webmail, {ADA: ada, BOB: bob}, "Loom issue 219", sender=LOOM, headers={"List-Unsubscribe": MAILTO})
    adas = ada.get(f"/api/cleanup/sender?addr={LOOM}").json
    assert adas["unsub"]["method"] == "mailto", adas
    # Ada's token, for the same sender and the same list, in Bob's session: keyed with her App's secret, it is no token
    # of his, and nothing is sent for him.
    stolen = bob.post("/api/cleanup/execute", {"from_addr": LOOM, "do_unsubscribe": True,
                                               "confirm_token": adas["confirm_token"]})
    assert stolen.status == 200 and stolen.json["status"] == "no_token", stolen
    assert bob.get("/api/outbox").json["items"] == []
    # In her own session it is good.
    hers = ada.post("/api/cleanup/execute", {"from_addr": LOOM, "do_unsubscribe": True,
                                             "confirm_token": adas["confirm_token"]})
    assert hers.json["status"] == "mailto_sent", hers
    assert [i["to"] for i in ada.get("/api/outbox").json["items"]] == [["unsubscribe@loom.example.test"]]
    assert bob.get("/api/outbox").json["items"] == []


def test_a_plan_one_person_previewed_is_no_plan_in_anothers_session(webmail, anthropic_api):
    # The install's AI key, sealed by its admin: every person's App reads it.
    guard.KEYCHAIN.add("anthropic-api-key", anthropic_api.KEY, replace=True)
    ada, bob = signed_in(webmail, ADA), signed_in(webmail, BOB)
    # Lin's message among others, so a plan over it isn't one over most of the mailbox, which is refused.
    for n in range(4):
        webmail.imap.deliver(ADA, "INBOX", message(ADA, f"Issue {n}", sender=LOOM))
    delivered(webmail, {ADA: ada, BOB: bob}, "Lunch on Friday?")
    for browser in (ada, bob):
        assert browser.post("/api/preferences", {"ai_enabled": True}).status == 200
    anthropic_api.queue(fa.answer({"intent": "act", "verb": "archive", "filter": FROM_LIN}))
    plan = ada.post("/api/ai/do-plan", {"cmd": "archive that"})
    assert plan.status == 200 and plan.json["intent"] == "act" and plan.json["count"] == 1, plan
    assert bob.post("/api/ai/do-confirm", {"plan": plan.json["plan"]}).status == 410
    webmail.settle()
    assert [i["subject"] for i in inbox(bob, BOB)] == ["Lunch on Friday?"]
    assert "Lunch on Friday?" in [i["subject"] for i in inbox(ada, ADA)]
    # Bob's try didn't take it: it is still Ada's to confirm.
    assert ada.post("/api/ai/do-confirm", {"plan": plan.json["plan"]}).status == 200


# ── what a person chooses, and what they try ──────────────────────────────────────────────────────────────────────

def test_a_person_chooses_no_credential_and_tries_no_server_of_their_own(webmail):
    ada = signed_in(webmail, ADA)
    synced(webmail, ada)
    logins = len(webmail.imap.token_logins)
    [before] = ada.get("/api/accounts").json["accounts"]
    for credential in ({"style": "env", "value": "MAILMIND_PROTON_BRIDGE_PASS"}, {"var": "ANTHROPIC_API_KEY"},
                       {"ref": "op://Private/Mail/password"}, {"style": "keychain", "value": "a-password-0000"},
                       {"style": "session"}, {"style": "nothing-known"}, "a-password-0000"):
        r = ada.post("/api/accounts/edit", {"email": ADA, "credential": credential})
        assert r.status == 400 and r.json["type"] == "/problems/refused", (credential, r)
    # The config file's own words for one are no name a request has: they say nothing, and nothing changes.
    for credential in ({"env": "ANTHROPIC_API_KEY"}, {"op": "op://Private/Mail/password"}, {"session": "install"},
                       {"keychain": "anthropic-api-key"}, {"plain": "a-password-0000"}, {"proton_bridge": True}):
        r = ada.post("/api/accounts/edit", {"email": ADA, "credential": credential})
        assert r.status == 200, (credential, r)
        assert ada.get("/api/accounts").json["accounts"] == [before], credential
    # Nor the server it is reached on: not the back channel's port on the same host, nor any other host.
    for moved in ({"port": 8080}, {"host": "10.0.0.5"}, {"smtp_host": "169.254.169.254"}):
        r = ada.post("/api/accounts/edit", {"email": ADA, **moved})
        assert (r.status, r.json) == (400, problems.refused(PROVISIONED_REFUSED)), moved
    # Nor a server tried by hand.
    draft = {"email": "other@example.test", "type": "imap", "host": "127.0.0.1", "port": 8080, "starttls": False,
             "credential": {"style": "keychain", "value": "a-password-0000"}}
    r = ada.post("/api/accounts/test", {"draft": draft})
    assert (r.status, r.json) == (400, problems.refused(ONLY_PROVISIONED))
    [account] = ada.get("/api/accounts").json["accounts"]
    assert account["email"] == ADA and account["port"] == webmail.imap.port
    assert len(webmail.imap.token_logins) == logins, "nothing logged in for any of it"


# ── what a person's App sees of the install ───────────────────────────────────────────────────────────────────────

def test_the_installs_own_claude_key_variable_never_reaches_a_person(ai, tiny_build, tmp_path_factory):
    """The `ai` fixture puts ANTHROPIC_API_KEY in the install's environment before it starts: a person's App never sees
    it, and their AI is off until the admin seals the install's key."""
    with served.served_people(tiny_build, tmp_path_factory, conftest.NOW, conftest._home) as install:
        ada = AppClient(install.port)
        assert ada.sign_in(install.provider, ADA).status == 303
        assert ada.post("/api/preferences", {"ai_enabled": True}).status == 200
        said = ada.get("/api/digest").json["ai"]
        assert (said["engine"], said["off"], said["key_from"]) == ("none", "no-key", "")
        ada.post("/api/ai/ask", {"question": "What came today?"})
        ada.post("/api/ai/summarize", {"account": ADA, "text": "A note."})
        assert ai.requests == [], "nothing was asked of Claude's API with the install's variable"
        guard.KEYCHAIN.add("anthropic-api-key", ai.KEY, replace=True)
        said = ada.get("/api/digest").json["ai"]
        assert (said["engine"], said["off"], said["key_from"]) == ("api", None, "the install")


# ── a session ─────────────────────────────────────────────────────────────────────────────────────────────────────

def test_a_session_id_planted_before_a_sign_in_is_never_the_signed_in_one(install):
    browser = AppClient(install.port)
    planted = "A" * 43
    browser.cookies[SESSION] = planted
    assert browser.get("/api/accounts").status == 401
    assert browser.sign_in(install.provider, ADA).status == 303
    assert browser.cookies[SESSION] != planted
    assert browser.get("/api/accounts").status == 200
    someone = AppClient(install.port)
    someone.cookies[SESSION] = planted
    assert someone.get("/api/accounts").status == 401


def test_sign_out_is_a_post_alone(install):
    install.sign_in(ADA)
    got = install.get("/auth/logout")
    assert got.status == 405 and got.headers.get("allow") == "POST"
    assert install.get("/api/accounts").status == 200, "still signed in"


# ── who is an admin ───────────────────────────────────────────────────────────────────────────────────────────────

def test_a_custom_role_and_a_disabled_admin_are_no_admin(install):
    """Who is an admin is kept for a minute on the frozen clock, so the roles are given before anyone asks."""
    install.provider.people[ADA].roles = {"@type": "Custom", "roleIds": {"admin": True}}
    install.provider.make_admin(BOB)
    install.sign_in(ADA)
    bob = AppClient(install.port)
    assert bob.sign_in(install.provider, BOB).status == 303
    # Disabled as the directory lists him; the provider's own check of him is test_http_people_sessions.py's.
    install.provider.people[BOB].permissions = {"@type": "Merge", "disabledPermissions": {"authenticate": True}}
    assert install.get("/api/admin/people").status == 403, "a custom role, whatever it is called"
    assert bob.get("/api/admin/people").status == 403, "the built-in role, but disabled"
    assert bob.post("/api/admin/retention", {"days": 9}).status == 403
    # Once what the directory said is asked again, the built-in role, not disabled, is an admin's.
    install.provider.make_admin(ADA)
    install.provider.people[BOB].permissions = {"@type": "Inherit"}
    install.clock.shift(timedelta(seconds=ADMIN_CACHED))
    assert install.get("/api/admin/people").status == 200
    assert bob.post("/api/admin/retention", {"days": 9}).status == 200
