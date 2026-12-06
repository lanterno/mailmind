"""The install's webmail in people mode: compose.yaml hands it the sign-in's and the mail host's variables, install.sh
keeps the mail host and its ports in .env, and a browser that asks the webmail to sign in is sent to the install's
Stalwart by its public name, never to the back channel on loopback.

The first tests read compose.yaml or run install.sh on stand-ins, and run everywhere; the rest are marked `install`
(conftest.py says where they run).
"""
import json
import pathlib
import shutil
import subprocess
from urllib.parse import parse_qs, urlsplit

import pytest

DEPLOY = pathlib.Path(__file__).resolve().parents[2] / "deploy"
WEBMAIL = "webmail.example.test"
MAIL = "mail.example.test"
CLIENT_ID = "mailmind-webmail"


def _compose_environment(tmp_path, env_text):
    """The mailmind service's environment, as compose.yaml reads with `env_text` for its .env."""
    if not shutil.which("docker"):
        pytest.skip("no docker here")
    (tmp_path / "install-key").touch()
    (tmp_path / ".env").write_text(env_text)
    done = subprocess.run(
        ["docker", "compose", "-f", str(DEPLOY / "compose.yaml"), "--project-directory", str(tmp_path),
         "--env-file", str(tmp_path / ".env"), "config", "--format", "json"],
        capture_output=True, text=True, timeout=60)
    assert done.returncode == 0, done.stderr
    return json.loads(done.stdout)["services"]["mailmind"]["environment"]


NAMES = """MAIL_DOMAIN=example.test
MAIL_NAME=mail.example.test
WEBMAIL_NAME=webmail.example.test
ACME_EMAIL=postmaster@example.test
"""


# ── compose.yaml ─────────────────────────────────────────────────────────────────────────────────────────────────


def test_the_webmail_signs_people_in_through_the_install_s_stalwart(tmp_path):
    environment = _compose_environment(tmp_path, NAMES)
    assert environment["MAILMIND_SIGN_IN_ISSUER"] == f"https://{MAIL}"
    assert environment["MAILMIND_SIGN_IN_VIA"] == "http://127.0.0.1:8080"
    assert environment["MAILMIND_SIGN_IN_CLIENT"] == CLIENT_ID
    assert environment["MAILMIND_PUBLIC_NAME"] == WEBMAIL
    # Its mail is on Stalwart's name, on IMAP's and submission's TLS ports, unless .env says otherwise.
    assert environment["MAILMIND_MAIL_HOST"] == MAIL
    assert environment["MAILMIND_MAIL_IMAP_PORT"] == "993"
    assert environment["MAILMIND_MAIL_SMTP_PORT"] == "465"
    assert "MAILMIND_DB_KEY" not in environment


def test_dot_env_moves_the_webmail_s_mail_host_and_ports(tmp_path):
    environment = _compose_environment(
        tmp_path, NAMES + "MAILMIND_MAIL_HOST=127.0.0.1\nMAILMIND_MAIL_IMAP_PORT=1993\nMAILMIND_MAIL_SMTP_PORT=1465\n")
    assert environment["MAILMIND_MAIL_HOST"] == "127.0.0.1"
    assert environment["MAILMIND_MAIL_IMAP_PORT"] == "1993"
    assert environment["MAILMIND_MAIL_SMTP_PORT"] == "1465"
    # The sign-in stays on Stalwart's public name whatever host the mail is reached at.
    assert environment["MAILMIND_SIGN_IN_ISSUER"] == f"https://{MAIL}"


# ── install.sh and .env ──────────────────────────────────────────────────────────────────────────────────────────


def _settings(env):
    return dict(line.split("=", 1) for line in env.read_text().splitlines() if "=" in line and line[0] != "#")


def test_install_writes_the_mail_host_and_its_ports_into_dot_env(stand_in_install):
    done = stand_in_install.run()
    assert done.returncode == 0, done.stderr
    settings = _settings(stand_in_install.env)
    assert settings["MAILMIND_MAIL_HOST"] == MAIL
    assert settings["MAILMIND_MAIL_IMAP_PORT"] == "993"
    assert settings["MAILMIND_MAIL_SMTP_PORT"] == "465"


def test_stalwart_never_bans_the_addresses_the_webmail_reaches_it_from(stand_in_install):
    """Loopback, this server's own addresses and those its mail server's name resolves to, each once
    (conftest.py's stand-ins for hostname and getent)."""
    done = stand_in_install.run()
    assert done.returncode == 0, done.stderr
    allowed = (stand_in_install.home / "webmail-from").read_text()
    assert allowed == "127.0.0.1/32,192.0.2.10/32,2001:db8::10/128,198.51.100.7/32"


def test_a_webmail_on_loopback_has_only_loopback_never_banned(stand_in_install):
    with stand_in_install.env.open("a") as env:
        env.write("MAILMIND_MAIL_HOST=127.0.0.1\n")
    done = stand_in_install.run()
    assert done.returncode == 0, done.stderr
    assert (stand_in_install.home / "webmail-from").read_text() == "127.0.0.1/32"


def test_install_keeps_the_mail_host_dot_env_names(stand_in_install):
    with stand_in_install.env.open("a") as env:
        env.write("MAILMIND_MAIL_HOST=127.0.0.1\nMAILMIND_MAIL_IMAP_PORT=1993\n")
    done = stand_in_install.run()
    assert done.returncode == 0, done.stderr
    written = stand_in_install.env.read_text()
    assert written.count("MAILMIND_MAIL_HOST=") == 1 and written.count("MAILMIND_MAIL_IMAP_PORT=") == 1
    settings = _settings(stand_in_install.env)
    assert settings["MAILMIND_MAIL_HOST"] == "127.0.0.1"
    assert settings["MAILMIND_MAIL_IMAP_PORT"] == "1993"
    assert settings["MAILMIND_MAIL_SMTP_PORT"] == "465"


@pytest.mark.parametrize("setting", [
    "MAILMIND_MAIL_HOST=https://mail.example.test",
    "MAILMIND_MAIL_HOST=Mail.Example.Test",
    "MAILMIND_MAIL_IMAP_PORT=0",
    "MAILMIND_MAIL_IMAP_PORT=65536",
    "MAILMIND_MAIL_SMTP_PORT=465s",
])
def test_install_refuses_a_mail_host_or_port_that_isn_t_one_before_anything_is_made(stand_in_install, setting):
    with stand_in_install.env.open("a") as env:
        env.write(setting + "\n")
    done = stand_in_install.run()
    assert done.returncode == 1, done.stderr
    assert f"{setting.split('=')[0]} isn't one" in done.stderr
    assert not (stand_in_install.folder / "install-key").exists()


# ── The sign-in, on the install ──────────────────────────────────────────────────────────────────────────────────


@pytest.mark.install
def test_signing_in_sends_the_browser_to_stalwart_s_authorization_endpoint_by_its_public_name(install):
    discovered = install.curl(f"https://{MAIL}/.well-known/openid-configuration", at=install.outside)
    assert discovered.status == 200, discovered
    authorization = json.loads(discovered.body)["authorization_endpoint"]
    assert authorization.startswith(f"https://{MAIL}/"), authorization

    answer = install.curl(f"https://{WEBMAIL}/auth/login", at=install.outside)
    assert answer.status == 302, answer
    location = answer.headers["location"]
    assert location.startswith(authorization + "?"), location
    assert "127.0.0.1" not in location and ":8080" not in location
    asked = parse_qs(urlsplit(location).query)
    assert asked["client_id"] == [CLIENT_ID]
    assert asked["redirect_uri"] == [f"https://{WEBMAIL}/auth/callback"]
    assert asked["response_type"] == ["code"] and asked["code_challenge_method"] == ["S256"]
    # The sign-in's own cookie, which only HTTPS carries back.
    assert "Secure" in answer.headers.get("set-cookie", "") and "HttpOnly" in answer.headers["set-cookie"]


@pytest.mark.install
def test_the_api_without_a_session_answers_401_with_where_to_sign_in(install):
    answer = install.curl(f"https://{WEBMAIL}/api/accounts", at=install.outside,
                          headers=["Sec-Fetch-Site: same-origin"])
    assert answer.status == 401, answer
    problem = json.loads(answer.body)
    assert problem["type"] == "/problems/sign-in" and problem["login"] == "/auth/login", problem


@pytest.mark.install
def test_the_page_without_a_session_sends_the_browser_to_sign_in(install):
    answer = install.curl(f"https://{WEBMAIL}/", at=install.outside)
    assert answer.status == 302 and answer.headers["location"] == "/auth/login", answer
    assert answer.headers.get("strict-transport-security", "").startswith("max-age="), answer.headers
