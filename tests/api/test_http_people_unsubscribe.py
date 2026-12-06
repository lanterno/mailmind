"""One-click unsubscribe in people mode (install_mail.served_with_mail: the served program, its mail server on fakes):
what a person's App reaches beyond the install's mail server, through PersonOutside
(core/crates/mm-server/src/person_outside.rs, whose rule core/crates/mm-server/tests/person_outside.rs holds).

A public host is let through: the one-click POST gets as far as the served program's tripwire, the suites' stand-in for
everything off this machine, which refuses it and says so (`check`). A private address is refused by the person's
reach before anything is asked: the tripwire never hears of it. A loopback fake the test allowance names is let
through by the person's reach, and refused still by one-click's own guard (mm-oneclick's `ssrf_blocked`), so nothing
connects to it. The POST itself, made to a server that takes it, is core/crates/mm-oneclick/tests/post.rs's: a served
App posts only over https to a public address, which no suite reaches.
"""
import json
import socket
import threading
from urllib.parse import urlencode

import pytest

import conftest
import install_mail
from install_mail import ADA, inbox, message, signed_in, synced

LIST = "news@loom.example.test"


@pytest.fixture
def webmail(tiny_build, tmp_path_factory):
    with install_mail.served_with_mail(tiny_build, tmp_path_factory, conftest.NOW, conftest._home) as server:
        yield server


def listed_issue(webmail, browser, unsubscribe):
    """An issue of the Loom's in ada's INBOX offering one-click unsubscribe at `unsubscribe`, synced and opened, so its
    body is stored; the preview's confirm token for its sender."""
    raw = message(ADA, "Loom issue 219", sender=LIST, headers={
        "List-Unsubscribe": f"<{unsubscribe}>", "List-Unsubscribe-Post": "List-Unsubscribe=One-Click"})
    webmail.imap.deliver(ADA, "INBOX", raw)
    synced(webmail, browser)
    copy = next(i for i in inbox(browser, ADA) if i["subject"] == "Loom issue 219")
    assert browser.get("/api/message/body?" + urlencode({"key": copy["key"], "account": ADA,
                                                         "folder": "INBOX", "uid": copy["uid"]})).status == 200
    preview = browser.get(f"/api/cleanup/sender?addr={LIST}").json
    assert preview["unsub"]["method"] == "one-click", preview
    return preview["confirm_token"]


def unsubscribed(browser, token):
    r = browser.post("/api/cleanup/execute", {"from_addr": LIST, "do_unsubscribe": True, "confirm_token": token})
    assert r.status == 200, r
    return r.json


def tripped(webmail):
    """What the tripwire refused since it was last asked, taken, so the fixture's own check finds nothing more."""
    said = webmail.answer("check")
    return [] if said == "ok" else json.loads(said.removeprefix("problems "))


def test_a_public_host_is_let_through_to_the_tripwire(webmail):
    ada = signed_in(webmail, ADA)
    said = unsubscribed(ada, listed_issue(webmail, ada, "https://198.51.100.7/u/ada-219"))
    assert (said["method"], said["status"], said["http_status"]) == ("one-click", "failed", 0), said
    refused = tripped(webmail)
    assert refused == ["connect to \"198.51.100.7\""], "the person's reach let the public host through"


def test_a_private_address_is_refused_before_anything_is_asked(webmail):
    ada = signed_in(webmail, ADA)
    said = unsubscribed(ada, listed_issue(webmail, ada, "https://10.20.30.40/u/ada-219"))
    assert (said["method"], said["status"], said["http_status"]) == ("one-click", "failed", 0), said
    assert tripped(webmail) == [], "the tripwire never heard of it"


@pytest.fixture
def listener():
    """A loopback port that counts the connections made to it, as a list's server there would take them."""
    sock = socket.socket()
    sock.bind(("127.0.0.1", 0))
    sock.listen()
    sock.settimeout(0.2)
    made = []
    done = threading.Event()

    def accept():
        while not done.is_set():
            try:
                conn, _ = sock.accept()
            except OSError:
                continue
            made.append(conn)
            conn.close()

    thread = threading.Thread(target=accept, daemon=True)
    thread.start()
    try:
        yield sock.getsockname()[1], made
    finally:
        done.set()
        thread.join(2)
        sock.close()


def test_a_loopback_host_the_test_allows_is_still_refused_by_one_click(webmail, listener):
    port, made = listener
    ada = signed_in(webmail, ADA)
    said = unsubscribed(ada, listed_issue(webmail, ada, f"https://127.0.0.1:{port}/u/ada-219"))
    assert (said["method"], said["status"], said["http_status"]) == ("one-click", "failed", 0), said
    assert made == [], "nothing connected to it"
    assert tripped(webmail) == []
