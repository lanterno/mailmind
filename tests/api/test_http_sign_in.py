"""Signing in and out of a webmail install, against the served program in people mode (served.served_people) and the
fake provider it signs people in through (fakes/oidc_server.py): the session's cookie, the token its page carries, and
the session ended by a sign-out.
"""
import os
import re

import pytest

import conftest
import route_tables
import served
from app_client import CSRF_META

ADA = "ada@example.test"
BOB = "bob@example.test"
SESSION = "__Host-mm_session"


@pytest.fixture
def webmail(tiny_build, tmp_path_factory):
    with served.served_people(tiny_build, tmp_path_factory, conftest.NOW, conftest._home) as server:
        yield server


def page_of(app):
    page = app.navigate("/")
    assert page.status == 200, page.status
    return page.body.decode()


def test_nobody_is_signed_in_until_they_sign_in(webmail):
    asked = webmail.get("/api/accounts")
    assert asked.status == 401
    assert asked.json["login"] == "/auth/login"
    page = webmail.navigate("/")
    assert page.status == 302 and page.headers["location"] == "/auth/login"


def test_a_person_signed_in_gets_their_page_with_a_token_of_their_session(webmail):
    back = webmail.sign_in(ADA)
    assert back.status == 303 and back.headers["location"] == "/"
    assert set(webmail.cookies) == {SESSION}, "the sign-in's own cookie is cleared, the session's kept"
    token = CSRF_META.search(page_of(webmail)).group(1)
    assert token == webmail.csrf and token != "__CSRF_TOKEN__"
    assert webmail.get("/api/accounts").status == 200
    # Their mail is in a folder of their own, under people/, with no database beside the install's key.
    people = os.listdir(webmail.home / "people")
    assert len(people) == 1 and re.fullmatch(r"[0-9a-f]{32}", people[0])
    assert sorted(os.listdir(webmail.home)) == ["install-key", "people"]


def test_a_sign_in_comes_back_to_the_page_it_began_on(webmail):
    back = webmail.sign_in(ADA, next_path="/all")
    assert back.status == 200 and b"url=/all" in back.body


def test_a_wrong_password_signs_nobody_in(webmail):
    refused = webmail.sign_in(ADA, password="not-the-password")
    assert refused.status == 401
    assert SESSION not in webmail.cookies
    assert webmail.get("/api/accounts").status == 401


def test_two_people_each_get_their_own_folder(webmail):
    webmail.sign_in(ADA)
    webmail.sign_out()
    webmail.sign_in(BOB)
    assert webmail.get("/api/accounts").status == 200
    assert len(os.listdir(webmail.home / "people")) == 2


def test_signing_out_ends_the_session(webmail):
    webmail.sign_in(ADA)
    session = webmail.cookies[SESSION]
    out = webmail.sign_out()
    assert out.status == 303
    assert out.headers["location"].startswith(webmail.provider.issuer + "/auth/logout?")
    assert SESSION not in webmail.cookies, "the session's cookie is cleared"
    # The session itself is over: its cookie, sent again, signs no one in.
    webmail.cookies[SESSION] = session
    assert webmail.get("/api/accounts").status == 401


def test_a_sign_out_without_the_sessions_token_is_refused(webmail):
    webmail.sign_in(ADA)
    refused = webmail.post("/auth/logout", headers={"X-CSRF-Token": "x" * 43})
    assert refused.status == 403
    assert webmail.get("/api/accounts").status == 200, "the session goes on"


def test_every_name_the_sign_in_reads_is_one_the_document_declares(webmail):
    """The front's sign-in routes (`x-front`), which the walk of every route (test_http_asked_names.py) leaves out: a
    sign-in that comes back to a page, then a sign-out by the page's form, the token in its body. Each name read of
    their query strings and of the form is one api/openapi.json declares for its route, and each it declares one read."""
    webmail.asked()
    assert webmail.sign_in(ADA, next_path="/").status == 303
    out = webmail.post("/auth/logout", f"csrf={webmail.csrf}".encode(),
                       headers={"Content-Type": "application/x-www-form-urlencoded", "X-CSRF-Token": None})
    assert out.status == 303, out.status
    read = {(method, path, part, name) for method, path, part, name in webmail.asked() if path.startswith("/auth/")}
    declared = set()
    for method, path, operation in route_tables.front_routes():
        if path.startswith("/auth/"):
            declared |= {(method, path, "query", p["name"]) for p in operation.get("parameters", []) if p["in"] == "query"}
            form = operation.get("requestBody", {}).get("content", {}).get("application/x-www-form-urlencoded", {})
            declared |= {(method, path, "body", name) for name in form.get("schema", {}).get("properties", {})}
    assert read == declared
