"""GET /api/shell: the shell the page runs in, who is signed in to it and what it may offer, as its use cases do it. The
desktop's (the served page) offers everything a person's own machine has; a webmail install's (served.served_people)
answers with the address signed in, the install's mailbox and its sign-in alone, and its mail server's admin page.
"""
import sys

import pytest

import conftest
import served

ADA = "ada@example.test"
GENTLEMAIL = ["gentlemail"] if sys.platform == "darwin" else []


@pytest.fixture
def webmail(tiny_build, tmp_path_factory):
    with served.served_people(tiny_build, tmp_path_factory, conftest.NOW, conftest._home) as server:
        yield server


def test_the_desktop_offers_what_a_persons_own_machine_has(app):
    assert app.get("/api/shell").json == {
        "shell": "desktop",
        "signed_in": None,
        "account_types": ["gmail", "imap", "proton", *GENTLEMAIL],
        "credential_styles": ["keychain", "op", "env", "proton_bridge"],
        "can": {"add_accounts": True, "proton_bridge": True, "local_models": True, "own_ai_key": True,
                "choose_ai_provider": True, "download_database": True},
        "secrets_kept": "keychain",
        "stalwart_admin_url": None,
    }


def test_the_webmail_answers_who_signed_in_and_offers_their_mailbox_alone(webmail):
    webmail.sign_in(ADA)
    assert webmail.get("/api/shell").json == {
        "shell": "webmail",
        "signed_in": {"email": ADA},
        "account_types": ["install"],
        "credential_styles": ["session"],
        "can": {"add_accounts": False, "proton_bridge": False, "local_models": False, "own_ai_key": False,
                "choose_ai_provider": False, "download_database": False},
        "secrets_kept": "sealed",
        "stalwart_admin_url": webmail.provider.issuer + "/admin",
    }


def test_each_person_is_told_their_own_address(webmail):
    webmail.sign_in(ADA)
    webmail.sign_out()
    webmail.sign_in("bob@example.test")
    assert webmail.get("/api/shell").json["signed_in"] == {"email": "bob@example.test"}


def test_nobody_signed_in_is_sent_to_sign_in(webmail):
    asked = webmail.get("/api/shell")
    assert asked.status == 401 and asked.json["login"] == "/auth/login"
