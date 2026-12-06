"""The loopback TLS pin, held from the routes in (docs/security.md): on loopback, where Proton Bridge's certificate can't be
verified, the first certificate an account meets at a `host:port` is pinned, and any other after it is refused after the
handshake and before a credential is sent: no LOGIN to the IMAP server, no AUTH to the SMTP server. Every world account is
on loopback behind STARTTLS, as Bridge is.

core/crates/mm-accounts/tests/directory.rs holds the pin's own rule (kept on first use, held to after) and
core/crates/mm-net/tests/tls.rs the certificate handed back for it; here the server is held to checking it before each
login it makes: a sync's, a queued move's, a tried account's, the outbox's.
"""
import json
from datetime import timedelta

from fixtures import world as w

WRONG = "sha256:" + "0" * 64
RECEIPT = "ada-inbox-05-receipt.eml"


def cfg(world):
    return json.loads((world.dir / "mailmind.config.json").read_text())


def pins(world, email=w.ADA):
    return next(a for a in cfg(world)["accounts"] if a["email"] == email).get("tls_pins")


def pin(app, world, email, where, fingerprint):
    """Pin `fingerprint` for `email` at `where`, as a certificate met before would have left it. The config is the
    server's while it runs, so it is stopped for the change."""
    with app.stopped():
        raw = cfg(world)
        entry = next(a for a in raw["accounts"] if a["email"] == email)
        entry.setdefault("tls_pins", {})[where] = fingerprint
        (world.dir / "mailmind.config.json").write_text(json.dumps(raw, indent=2))


def imap(world):
    return f"127.0.0.1:{world.server.port}"


def smtp(world):
    return f"127.0.0.1:{world.smtp.port}"


def logins(world, email=w.ADA):
    return len(world.server.commands_for(email, "LOGIN"))


def auths(world):
    return len(world.smtp.commands_for("AUTH"))


def sync(app):
    """A sync of every account, as the page's refresh sets one going, waited out."""
    assert app.post("/api/refresh", {}).json["ok"]
    app.settle()


def health(app, who=w.ADA):
    return next(a for a in app.get("/api/account-health").json["accounts"] if a["account"] == who)


def send(app, account=w.ADA, key="k-pin"):
    """A message queued and its Undo Send window waited out, then one pass of the outbox."""
    sent = app.post("/api/send", {"account": account, "mode": "new", "to": ["Lin Mori <lin@example.test>"],
                                  "subject": "Fabric order", "text": "Hi Lin", "idempotency_key": key})
    assert sent.json["ok"], sent.json
    app.clock.shift(timedelta(seconds=sent.json["undo_seconds"] + 1))
    app.work("outbox")


def test_the_first_login_pins_the_certificate_and_the_next_matches_it(app, world):
    assert pins(world) is None
    sync(app)
    assert pins(world) == {imap(world): "sha256:" + world.server.cert_sha256}
    assert logins(world) >= 1 and health(app)["healthy"]
    app.restart()                                              # nothing kept in memory: the file's pin is the one held to
    before = logins(world)
    sync(app)
    assert logins(world) > before and health(app)["healthy"]
    assert pins(world) == {imap(world): "sha256:" + world.server.cert_sha256}


def test_a_sync_sends_no_login_to_a_server_whose_certificate_changed(app, world):
    pin(app, world, w.ADA, imap(world), WRONG)
    sync(app)
    assert logins(world) == 0
    assert (health(app)["healthy"], health(app)["last_error_kind"], health(app)["last_error"]) == (False, "TLS_PIN", "TLSPinMismatch")
    assert pins(world) == {imap(world): WRONG}                 # the pin stands until it is trusted again
    assert logins(world, w.BEA) >= 1 and health(app, w.BEA)["healthy"]      # the same server, another account's own pin


def test_each_account_keeps_its_own_pins(app, world):
    pin(app, world, w.ADA, imap(world), WRONG)
    sync(app)
    assert pins(world, w.BEA) == {imap(world): "sha256:" + world.server.cert_sha256}
    assert pins(world, w.ADA) == {imap(world): WRONG}


def test_trying_an_account_whose_certificate_changed_says_so_and_sends_no_password(app, world):
    pin(app, world, w.ADA, imap(world), WRONG)
    r = app.post("/api/accounts/test", {"email": w.ADA}).json
    assert (r["connect"], r["error"]) == (False, "certificate changed")
    assert logins(world) == 0 and auths(world) == 0


def test_a_move_while_the_certificate_is_wrong_waits_in_the_queue_and_no_login_is_sent(app, world):
    pin(app, world, w.ADA, imap(world), WRONG)
    since = world.mark()
    r = app.post("/api/archive", {**world.copy(RECEIPT), "mutation_id": "m-1"})
    app.settle()
    assert r.status == 200 and r.json["status"] == "accepted", r.json
    assert app.get("/api/pending").json["waiting"] == 1                    # its try sent nothing, and it waits
    app.work("commands")
    assert logins(world) == 0 and world.writes(since) == []
    assert [box for _, box, _, _ in world.where(RECEIPT)["server"]] == ["INBOX"]


def test_trusting_the_certificate_again_pins_the_one_there_and_syncs(app, world):
    pin(app, world, w.ADA, imap(world), WRONG)
    sync(app)
    assert logins(world) == 0
    r = app.post("/api/accounts/trust-cert", {"email": w.ADA})
    assert (r.status, r.json) == (200, {"ok": True, "account": w.ADA})
    app.settle()
    assert pins(world) == {imap(world): "sha256:" + world.server.cert_sha256}
    assert logins(world) >= 1 and health(app)["healthy"]


def test_smtp_pins_its_own_endpoint_on_the_first_send(app, world):
    send(app)
    assert pins(world)[smtp(world)] == "sha256:" + world.smtp.cert_sha256
    assert auths(world) == 1 and len(world.smtp.messages) == 1


def test_a_send_makes_no_auth_to_an_smtp_server_whose_certificate_changed(app, world):
    pin(app, world, w.ADA, smtp(world), WRONG)
    send(app)
    assert auths(world) == 0 and world.smtp.messages == []
    assert not [c for c in world.smtp.commands if c["command"] in ("MAIL", "RCPT", "DATA")]
    [item] = app.get("/api/outbox").json["items"]
    assert item["state"] != "sent"                             # it waits: nothing was lost, and nothing went
    assert pins(world)[smtp(world)] == WRONG


def test_a_send_goes_once_the_smtp_certificate_is_trusted_again(app, world):
    pin(app, world, w.ADA, smtp(world), WRONG)
    send(app)
    assert auths(world) == 0
    assert app.post("/api/accounts/trust-cert", {"email": w.ADA}).json["ok"]
    app.settle()
    app.clock.shift(timedelta(hours=1))                        # past whatever the outbox waits before its next try
    app.work("outbox")
    assert auths(world) == 1 and len(world.smtp.messages) == 1
    assert pins(world)[smtp(world)] == "sha256:" + world.smtp.cert_sha256


def test_trying_an_account_whose_smtp_certificate_changed_makes_no_auth(app, world):
    pin(app, world, w.ADA, smtp(world), WRONG)
    r = app.post("/api/accounts/test", {"email": w.ADA}).json
    assert auths(world) == 0
    assert logins(world) == 1                                  # the incoming server is as it was, and let it in
    assert (r["connect"], r["error"]) == (False, "SMTP certificate changed")


def test_a_draft_for_a_new_address_pins_nothing(app, world):
    entry = world.add_account("dee@example.test")
    before = cfg(world)
    r = app.post("/api/accounts/test", {"draft": {
        "email": "dee@example.test", "type": "imap", "host": entry["host"], "port": entry["port"], "starttls": True,
        "smtp_host": entry["smtp_host"], "smtp_port": entry["smtp_port"],
        "credential": {"style": "keychain", "value": "app-password"}}})
    assert r.json["connect"] is True, r.json
    assert cfg(world) == before
