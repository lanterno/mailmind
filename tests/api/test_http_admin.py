"""The install's admin routes, against the served program in people mode (served.served_people) and the fake provider,
which lists its people as Stalwart's directory does (fakes/oidc_server.py's JMAP): only a person holding Stalwart's
built-in Admin role is answered, each change carries the session's CSRF token and is rate limited, a limit the admin
sets reaches the person's App, the AI key set is never echoed, and the log names each change by its class alone.

Who is an admin is kept for a minute (`CACHED`), and the served program's clock is frozen, so each test gives the roles
before anyone asks."""
import json

import pytest

import conftest
import guard
import route_tables
import schema_document
import served
from api import test_http_asked_names as asked_names
from api import test_http_declared_fields as declared_fields
from api import test_http_declared_kinds as declared_kinds
from app_client import AppClient
from fakes.oidc_server import FakeOIDC

ADA = "ada@example.test"
BOB = "bob@example.test"
PEOPLE = "/api/admin/people"
LIMIT = "/api/admin/people/limit"
AI_KEY = "/api/admin/ai-key"
AI_KEY_CLEAR = "/api/admin/ai-key/clear"
RETENTION = "/api/admin/retention"
# mm-server, routes/admin.rs: POSTS_BURST, the changes a session may make at once.
POSTS_BURST = 30
KEY = "sk-ant-api03-admin-set-for-tests"            # fictional


@pytest.fixture
def webmail(tiny_build, tmp_path_factory):
    # The install's read-only API key, sealed as install.sh seals it, which the directory is listed with.
    guard.KEYCHAIN.add("stalwart-api-key", FakeOIDC.API_KEY, replace=True)
    with served.served_people(tiny_build, tmp_path_factory, conftest.NOW, conftest._home) as server:
        yield server


def signed_in(webmail, email):
    """A browser of its own on the same install, `email` signed in on it."""
    browser = AppClient(webmail.port)
    back = browser.sign_in(webmail.provider, email)
    assert back.status == 303, back
    return browser


def admin(webmail):
    """ada, given the built-in Admin role and signed in; bob signed in too, so both have their mail open."""
    webmail.provider.make_admin(ADA)
    webmail.sign_in(ADA)
    return signed_in(webmail, BOB)


def said(response):
    """An answer's body as text."""
    body = response.body
    return json.dumps(body) if isinstance(body, (dict, list)) else bytes(body).decode("utf-8", "replace")


def log_text(webmail):
    with open(webmail.log_path, encoding="utf-8", errors="replace") as log:
        return log.read()


def test_someone_who_isnt_an_admin_is_refused_every_admin_route(webmail):
    bob = signed_in(webmail, BOB)
    assert bob.get(PEOPLE).status == 403
    for path, body in ((LIMIT, {"email": BOB, "daily_limit_usd": 100}), (AI_KEY, {"key": KEY}),
                       (AI_KEY_CLEAR, {}), (RETENTION, {"days": 7})):
        refused = bob.post(path, body)
        assert refused.status == 403, path
        assert refused.headers.get("cache-control") == "no-store"
    assert "anthropic-api-key" not in guard.KEYCHAIN.items()


def test_a_person_with_account_permissions_alone_is_no_admin(webmail):
    webmail.provider.permit(BOB, {"sysAccountGet": True, "sysAccountQuery": True, "sysAccountUpdate": True})
    bob = signed_in(webmail, BOB)
    assert bob.get(PEOPLE).status == 403
    assert bob.post(RETENTION, {"days": 7}).status == 403


def test_nobody_signed_in_is_sent_to_sign_in(webmail):
    assert AppClient(webmail.port).get(PEOPLE).status == 401


def test_an_admin_lists_everyone_the_directory_does(webmail):
    admin(webmail)
    webmail.provider.people[BOB].used = 2048
    webmail.provider.people[BOB].quota = 104857600
    listed = webmail.get(PEOPLE)
    assert listed.status == 200
    assert listed.headers.get("cache-control") == "no-store"
    people = {person["email"]: person for person in listed.json["people"]}
    assert set(people) == {ADA, BOB}
    assert people[ADA]["admin"] is True and people[BOB]["admin"] is False
    assert people[BOB]["opened"] is True and people[BOB]["disabled"] is False
    assert (people[BOB]["used_bytes"], people[BOB]["quota_bytes"]) == (2048, 104857600)
    assert people[ADA]["quota_bytes"] is None
    assert people[BOB]["ai_spent_today_micros"] == 0
    assert people[BOB]["ai_daily_limit_usd"] == 15.0
    assert listed.json["complete"] is True
    assert listed.json["retention_days"] == 30
    assert listed.json["ai_key_set"] is False


def test_each_admin_answer_is_held_to_the_schema_document(webmail):
    """The front's own routes (`x-front`) are among those whose answers api/openapi.json holds, as each App route's
    are: the admin page's types are written from it, so an answer renamed there would fail here."""
    admin(webmail)
    listed = webmail.get(PEOPLE)
    assert schema_document.fault_in("GET", PEOPLE, 200, "application/json", json.dumps(listed.json).encode()) is None
    renamed = {**listed.json, "retention": listed.json["retention_days"]}
    del renamed["retention_days"]
    assert "retention_days" in schema_document.fault_in("GET", PEOPLE, 200, "application/json", json.dumps(renamed).encode())
    kept = webmail.post(RETENTION, {"days": 60})
    assert kept.status == 200, kept.body
    assert schema_document.fault_in("POST", RETENTION, 200, "application/json", json.dumps({"ok": 1}).encode())


def test_every_name_an_admin_route_reads_is_one_the_document_declares(webmail):
    """The front's own routes (`x-front`), which no App answers and the walk of every route (test_http_asked_names.py)
    leaves out: each admin route is asked with a value for every field its body's schema names, and each name it reads
    of the request is one api/openapi.json declares for it, and each it declares one it reads. A route added tomorrow is
    walked with no edit here."""
    admin(webmail)
    walked = [(method, path, operation) for method, path, operation in route_tables.front_routes()
              if path.startswith("/api/admin/")]
    for method, path, operation in walked:
        if method == "GET":
            assert webmail.get(path).status == 200, path
        else:
            schema = declared_fields.body_schema(operation)
            webmail.post(path, asked_names.example(schema) if schema.get("properties") else {})
    asked = webmail.asked()
    assert asked_names.undeclared(asked) == []
    read = {(path, name) for _, path, part, name in asked if part == "body"}
    unread = [(path, name) for method, path, operation in walked if method == "POST"
              for name in asked_names.named(declared_fields.body_schema(operation)) if (path, name) not in read]
    assert unread == []
    # The walk read what it holds: every admin POST that takes a body asked a name of it.
    assert {path for path, _ in read} == {LIMIT, AI_KEY, RETENTION}


def test_every_field_an_admin_route_takes_is_read_as_the_kind_the_document_says(webmail):
    """The front's own routes, which the walk of every route's kinds (test_http_declared_fields.py) leaves out: within a
    body the route takes, each field in turn holds a value of a kind its schema doesn't allow, and the answer is the bad
    request a field's reading gives. A field added tomorrow is walked with no edit here."""
    admin(webmail)
    good = {LIMIT: {"email": BOB, "daily_limit_usd": 2.5}, AI_KEY: {"key": KEY}, RETENTION: {"days": 30}}
    walked = [(path, declared_fields.body_schema(operation)) for method, path, operation in route_tables.front_routes()
              if method == "POST" and path.startswith("/api/admin/")
              and declared_fields.body_schema(operation).get("properties")]
    assert {path for path, _ in walked} == set(good)
    unread = []
    for path, schema in walked:
        for name, field in schema["properties"].items():
            found = declared_fields.kinds(field)
            wrong = declared_kinds.wrong_for(found or set())
            r = webmail.post(path, {**good[path], name: wrong})
            if not found or not declared_fields.bad_request(r):
                unread.append((path, name, found, r.status, r.body))
    assert unread == []
    for path, body in good.items():
        assert webmail.post(path, body).status == 200, path
    assert webmail.post(AI_KEY_CLEAR).status == 200


def test_a_change_without_the_sessions_token_or_with_another_persons_is_refused(webmail):
    bob = admin(webmail)
    assert webmail.post(RETENTION, {"days": 10}, headers={"X-CSRF-Token": ""}).status == 403
    assert webmail.post(RETENTION, {"days": 10}, headers={"X-CSRF-Token": bob.csrf}).status == 403
    assert webmail.post(RETENTION, {"days": 10}, headers={"Origin": "https://elsewhere.example.test"}).status == 403
    assert webmail.get(PEOPLE).json["retention_days"] == 30
    assert webmail.post(RETENTION, {"days": 10}).status == 200
    assert webmail.get(PEOPLE).json["retention_days"] == 10


def test_a_session_makes_thirty_changes_a_minute_then_waits(webmail):
    admin(webmail)
    for _ in range(POSTS_BURST):
        assert webmail.post(RETENTION, {"days": 8}).status == 200
    turned = webmail.post(RETENTION, {"days": 9})
    assert turned.status == 429
    assert int(turned.headers["retry-after"]) >= 1
    assert webmail.get(PEOPLE).json["retention_days"] == 8
    # Another admin session has a bucket of its own.
    other = signed_in(webmail, ADA)
    assert other.post(RETENTION, {"days": 9}).status == 200


def test_a_limit_the_admin_sets_reaches_the_persons_app(webmail):
    bob = admin(webmail)
    assert bob.get("/api/preferences").json["preferences"]["ai_daily_limit_usd"] == 15.0
    set_ = webmail.post(LIMIT, {"email": BOB, "daily_limit_usd": 2.5})
    assert set_.status == 200 and set_.json["ai_daily_limit_usd"] == 2.5
    assert bob.get("/api/preferences").json["preferences"]["ai_daily_limit_usd"] == 2.5
    assert bob.post("/api/preferences", {"ai_daily_limit_usd": 5}).status == 400
    people = {person["email"]: person for person in webmail.get(PEOPLE).json["people"]}
    assert people[BOB]["ai_daily_limit_usd"] == 2.5 and people[ADA]["ai_daily_limit_usd"] == 15.0
    # Back to the install's default; someone the directory doesn't list, and a limit that can't be one, refused.
    assert webmail.post(LIMIT, {"email": BOB, "daily_limit_usd": None}).json["ai_daily_limit_usd"] == 15.0
    assert webmail.post(LIMIT, {"email": "nobody@example.test", "daily_limit_usd": 3}).status == 404
    assert webmail.post(LIMIT, {"email": BOB, "daily_limit_usd": 0}).status == 400
    assert webmail.post(LIMIT, {"email": BOB}).status == 400


def test_the_ai_key_set_is_sealed_and_never_echoed(webmail):
    admin(webmail)
    set_ = webmail.post(AI_KEY, {"key": KEY})
    assert set_.status == 200 and set_.json == {"ok": True, "ai_key_set": True}
    assert KEY not in said(set_)
    assert guard.KEYCHAIN.items()["anthropic-api-key"] == KEY
    listed = webmail.get(PEOPLE)
    assert listed.json["ai_key_set"] is True and KEY not in said(listed)
    assert webmail.post(AI_KEY, {"key": "two\nlines"}).status == 400
    assert webmail.post(AI_KEY, {"key": ""}).status == 400
    assert guard.KEYCHAIN.items()["anthropic-api-key"] == KEY
    cleared = webmail.post(AI_KEY_CLEAR)
    assert cleared.status == 200 and cleared.json == {"ok": True, "ai_key_set": False}
    assert "anthropic-api-key" not in guard.KEYCHAIN.items()
    assert KEY not in log_text(webmail)


def test_a_waiting_period_under_seven_days_is_refused(webmail):
    admin(webmail)
    refused = webmail.post(RETENTION, {"days": 3})
    assert refused.status == 400
    assert webmail.post(RETENTION, {"days": 3651}).status == 400
    assert webmail.get(PEOPLE).json["retention_days"] == 30
    kept = webmail.post(RETENTION, {"days": 7})
    assert kept.status == 200 and kept.json == {"ok": True, "retention_days": 7}


def test_a_role_taken_away_is_seen_once_reconcile_lists_the_directory(webmail):
    admin(webmail)
    assert webmail.get(PEOPLE).status == 200
    webmail.provider.people[ADA].roles = {"@type": "User"}
    assert webmail.get(PEOPLE).status == 200, "what the directory said is kept for a minute"
    webmail.reconcile()
    assert webmail.get(PEOPLE).status == 403


def test_the_log_names_each_change_by_its_class_and_no_address(webmail):
    admin(webmail)
    assert webmail.post(LIMIT, {"email": BOB, "daily_limit_usd": 4}).status == 200
    assert webmail.post(AI_KEY, {"key": KEY}).status == 200
    assert webmail.post(AI_KEY_CLEAR).status == 200
    assert webmail.post(RETENTION, {"days": 14}).status == 200
    log = log_text(webmail)
    audit = [line.split("[admin] ", 1)[1] for line in log.splitlines() if "[admin] " in line]
    assert audit == [f"an admin changed the install: {what}"
                     for what in ("limit_set", "ai_key_set", "ai_key_cleared", "retention_set")]
    assert "@example.test" not in log and KEY not in log
