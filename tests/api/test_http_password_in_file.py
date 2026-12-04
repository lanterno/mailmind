"""A password a person wrote in mailmind.config.json itself, over HTTP. The file never holds a secret, so MailMind
never uses one written there: the server starts all the same and the other accounts sync, this one's sync says why it
has no password (`PlaintextSecret`, of the kind NO_PASSWORD, which each client offers a password field for), a test of
its login says where the password goes instead, the log says so once as the server starts, and no answer, no log line
and no server ever holds what was written. Typed in Settings, it is kept in the Keychain and goes from the file.
"""
import json

import pytest

from fixtures import world as w

WRITTEN = "written-in-the-file-9Jd4Lm"      # where it should never be: nothing may show it, and no server hears it

WAYS = pytest.mark.parametrize("entry", [
    {"password": WRITTEN},
    {"credential": {"plain": WRITTEN}},
    {"credential": WRITTEN},
], ids=["under a key of its own", "as a plain credential", "as a bare credential"])


def config(world):
    return world.dir / "mailmind.config.json"


def write_it(app, world, entry):
    """Ada's entry as a person might write it by hand, in place of the credential that names the Keychain's item."""
    with app.stopped():
        written = json.loads(config(world).read_text())
        ada = next(a for a in written["accounts"] if a["email"] == w.ADA)
        del ada["credential"]
        ada.update(entry)
        config(world).write_text(json.dumps(written))


def sync(app):
    assert app.post("/api/refresh", {}).json["ok"]
    app.settle()


def health(app, who=w.ADA):
    return next(a for a in app.get("/api/account-health").json["accounts"] if a["account"] == who)


def listed(app, who=w.ADA):
    return next(a for a in app.get("/api/accounts").json["accounts"] if a["email"] == who)


def log(app):
    with open(app.log_path, encoding="utf-8", errors="replace") as lines:
        return lines.read()


@WAYS
def test_a_password_written_in_the_file_is_never_used_and_the_account_says_so(app, world, entry):
    before = len(log(app))
    write_it(app, world, entry)                       # the server started again over it: one account's fault stops nothing
    sync(app)
    said = health(app)
    assert (said["healthy"], said["last_error"], said["last_error_kind"]) == (False, "PlaintextSecret", "NO_PASSWORD")
    status = app.get("/api/digest").json["status"]
    assert (status[w.ADA]["health"], status[w.ADA]["msg"]) == ("error", "PlaintextSecret")
    assert status[w.BEA]["health"] == "ok"
    # Said to be written in the file, which the page and the Mac app say, not that no password is set.
    assert listed(app)["credential"] == {"style": "plain", "set": False, "in_file": True}
    assert listed(app, w.BEA)["credential"]["style"] == "keychain"

    tested = app.post("/api/accounts/test", {"email": w.ADA}).json
    assert (tested["connect"], tested["error"]) == (False, "no password")
    assert "MailMind never uses a password written there" in tested["says"]
    assert "Settings" in tested["says"] and "Keychain" in tested["says"]

    # What was written went nowhere: no login was tried with it, and no answer or log line holds it.
    assert world.server.commands_for(user=w.ADA, command="LOGIN") == []
    answers = [app.get(path).json for path in ("/api/accounts", "/api/account-health", "/api/digest")]
    assert not any(WRITTEN in json.dumps(answer) for answer in [*answers, tested])
    since = log(app)[before:]
    assert WRITTEN not in since
    # Said once as the server starts, by how many accounts and no more: an address is a person's.
    assert since.count("mailmind.config.json holds the password of 1 account(s) itself") == 1
    assert w.ADA not in since


@WAYS
def test_typed_in_settings_it_is_kept_in_the_keychain_and_goes_from_the_file(app, world, entry):
    write_it(app, world, entry)
    typed = {"style": "keychain", "value": w.PASSWORDS[w.ADA]}
    edited = app.post("/api/accounts/edit", {"email": w.ADA, "credential": typed}).json
    assert edited["account"]["credential"]["style"] == "keychain"
    assert WRITTEN not in config(world).read_text()
    sync(app)
    assert health(app)["healthy"] and app.get("/api/digest").json["status"][w.ADA]["health"] == "ok"
