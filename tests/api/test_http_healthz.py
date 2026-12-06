"""The health check, GET /healthz, on the server as a program in both its modes: the desktop's (`serving`, with a public
name as a proxy would reach it) and a webmail install's (served.served_people). It answers on a loopback name alone, with
no session, in counts and fixed codes and nothing of a person's; by the public name it is refused. In people mode it
counts the people whose mail is open and the sessions kept, and says `reconcile_refused` once a run of reconcile was
refused. Its 503 while an install starts is mm-server's tests/front.rs's; what the process holds, its tests/process_stats.rs.
"""
import json
import sys
import urllib.request

import pytest

import conftest
import guard
import served
from app_client import AppClient
from fakes.oidc_server import FakeOIDC

ADA = "ada@example.test"
BOB = "bob@example.test"
HEALTH = "/healthz"
PUBLIC = served.PUBLIC_NAME
FIELDS = {"ok", "people_open", "people_unopened", "people_sync_failing", "sessions", "rss_kib", "threads", "watch"}


@pytest.fixture
def named_app(request, world, tiny_build, tmp_path_factory):
    """The desktop's server, served by a public name too."""
    with served.serving(request, world, tiny_build, tmp_path_factory, conftest.NOW, conftest._home,
                        {"MAILMIND_PUBLIC_NAME": PUBLIC}) as server:
        yield server


@pytest.fixture
def webmail(tiny_build, tmp_path_factory):
    """A webmail install whose directory reconcile can list (the install's API key sealed, as install.sh seals it)."""
    guard.KEYCHAIN.add("stalwart-api-key", FakeOIDC.API_KEY, replace=True)
    with served.served_people(tiny_build, tmp_path_factory, conftest.NOW, conftest._home) as server:
        yield server


@pytest.fixture
def unlisted(tiny_build, tmp_path_factory):
    """A webmail install with no API key sealed, so every run of reconcile is refused."""
    with served.served_people(tiny_build, tmp_path_factory, conftest.NOW, conftest._home) as server:
        yield server


def checked(server, **headers):
    """The health check as what watches the machine asks it: no cookie, no token, from no page."""
    return AppClient(server.port).get(HEALTH, headers={"Sec-Fetch-Site": None, "X-CSRF-Token": None, **headers})


def fared(server):
    answered = checked(server)
    assert answered.status == 200, answered
    assert answered.headers.get("cache-control") == "no-store"
    assert set(answered.json) == FIELDS
    return answered


def holds_what_linux_says(body):
    """The process's memory and threads where Linux says them, and null elsewhere."""
    if sys.platform.startswith("linux"):
        return body["rss_kib"] > 0 and body["threads"] >= 1
    return body["rss_kib"] is None and body["threads"] is None


def test_the_desktops_server_answers_on_loopback_with_counts_alone(named_app):
    answered = fared(named_app)
    body = answered.json
    assert {k: body[k] for k in ("ok", "people_open", "people_unopened", "sessions", "watch")} == \
        {"ok": True, "people_open": 1, "people_unopened": 0, "sessions": 0, "watch": []}
    assert body["people_sync_failing"] in (0, 1)
    assert holds_what_linux_says(body)
    assert b"@" not in json.dumps(body).encode()
    assert checked(named_app, Host=f"localhost:{named_app.port}").status == 200


def test_the_desktops_server_refuses_it_by_the_public_name(named_app):
    refused = checked(named_app, Host=PUBLIC, Origin=f"https://{PUBLIC}")
    assert refused.status == 403
    assert refused.json["detail"] == "the health check answers on this machine alone"
    assert checked(named_app, Host="rebound.example.test").status == 403


def test_a_webmail_install_counts_people_and_sessions_and_names_no_one(webmail):
    before = fared(webmail).json
    assert {k: before[k] for k in ("ok", "people_open", "people_unopened", "people_sync_failing", "sessions",
                                    "watch")} == \
        {"ok": True, "people_open": 0, "people_unopened": 0, "people_sync_failing": 0, "sessions": 0, "watch": []}
    webmail.sign_in(ADA)
    bob = AppClient(webmail.port)
    assert bob.sign_in(webmail.provider, BOB).status == 303
    after = fared(webmail)
    assert (after.json["people_open"], after.json["sessions"]) == (2, 2)
    assert holds_what_linux_says(after.json)
    said = json.dumps(after.json)
    assert "@" not in said and "example.test" not in said


def test_a_webmail_install_refuses_it_by_the_public_name_signed_in_or_not(webmail):
    webmail.sign_in(ADA)
    by_name = {"Host": PUBLIC, "Origin": f"https://{PUBLIC}"}
    assert checked(webmail, **by_name).status == 403
    refused = webmail.get(HEALTH, headers=by_name)
    assert refused.status == 403
    assert refused.json["detail"] == "the health check answers on this machine alone"
    assert refused.headers.get("strict-transport-security")


def test_a_refused_reconcile_raises_its_watch_code(unlisted):
    unlisted.sign_in(ADA)
    assert unlisted.reconcile()["refused"]
    body = fared(unlisted).json
    assert (body["ok"], body["watch"]) == (False, ["reconcile_refused"])


def test_the_watch_code_goes_once_a_run_is_trusted_and_comes_back_on_a_doubtful_listing(webmail):
    webmail.sign_in(ADA)
    assert AppClient(webmail.port).sign_in(webmail.provider, BOB).status == 303
    assert webmail.reconcile()["refused"] is None
    assert fared(webmail).json["watch"] == []
    # The directory drops both people it knows at once: a listing in doubt, which removes nobody.
    webmail.provider.delete(ADA)
    webmail.provider.delete(BOB)
    assert webmail.reconcile()["refused"]
    body = fared(webmail).json
    assert (body["ok"], body["watch"]) == (False, ["reconcile_refused"])
    assert webmail.open_apps() == 2


def test_its_body_is_spelled_as_the_install_s_watch_reads_it(unlisted):
    # deploy/watch.sh reads the body with grep, and tests/install/test_watch.py's stand-in spells it as json.dumps does.
    unlisted.sign_in(ADA)
    assert unlisted.reconcile()["refused"]
    with urllib.request.urlopen(f"http://127.0.0.1:{unlisted.port}{HEALTH}", timeout=10) as answered:
        said = answered.read().decode()
    assert said == json.dumps(json.loads(said))
    assert '"watch": ["reconcile_refused"]' in said
