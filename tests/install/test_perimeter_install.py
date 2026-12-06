"""A customer's install's perimeter, as deploy/install.sh leaves it (conftest.py says where it runs): the names Caddy
answers and refuses, OAuth client registration shut, Stalwart's API key and its PROXY listener out of reach from
outside, its listeners where the install binds them, no code in Caddy's output, and the recovery admin gone.

The first tests read the install's files alone and run everywhere; the rest are marked `install`.
"""
import json
import pathlib
import re
import shutil
import subprocess
import sys
import time

import pytest

DEPLOY = pathlib.Path(__file__).resolve().parents[2] / "deploy"
WEBMAIL = "webmail.example.test"
MAIL = "mail.example.test"
STALWART_NAMES = (MAIL, "autoconfig.example.test", "autodiscover.example.test", "mta-sts.example.test")
CLIENT_ID = "mailmind-webmail"


def run(*args, check=True):
    return subprocess.run(args, capture_output=True, text=True, check=check, timeout=60)


def _caddyfile(path):
    """A Caddyfile's lines, without comments or blank lines, each stripped."""
    lines = (re.sub(r"(^|\s)#.*", "", line).strip() for line in path.read_text().splitlines())
    return [line for line in lines if line]


# ── The install's files ──────────────────────────────────────────────────────────────────────────────────────────


@pytest.mark.parametrize("name", ["Caddyfile", "ci/Caddyfile.internal"])
def test_no_site_upstreams_stalwarts_back_channel_or_keeps_an_access_log(name):
    lines = _caddyfile(DEPLOY / name)
    assert not [line for line in lines if ":8080" in line]
    # The one `log` is the global options' (Caddy's own log, which drops the callback's code): no site has one.
    depth, logs = 0, []
    for line in lines:
        if re.match(r"log\b", line):
            logs.append(depth)
        depth += line.count("{") - line.count("}")
    assert logs == [1]
    assert not [line for line in lines if re.match(r"encode\b", line)]


def test_ci_caddyfile_is_the_install_s_with_caddy_s_own_certificates():
    install = _caddyfile(DEPLOY / "Caddyfile")
    ci = _caddyfile(DEPLOY / "ci" / "Caddyfile.internal")
    ci = [line for line in ci if line not in ("local_certs", "skip_install_trust")]
    at = ci.index("tls internal")
    ci[at:at + 1] = ["tls {", "issuer acme {", "disable_http_challenge", "}", "}"]
    assert ci == install


def test_compose_reads_with_the_example_names(tmp_path):
    if not shutil.which("docker"):
        pytest.skip("no docker here")
    (tmp_path / "install-key").touch()
    done = subprocess.run(
        ["docker", "compose", "-f", str(DEPLOY / "compose.yaml"), "--project-directory", str(tmp_path),
         "--env-file", str(DEPLOY / ".env.example"), "config", "--quiet"],
        capture_output=True, text=True, timeout=60)
    assert done.returncode == 0, done.stderr


# ── The names ────────────────────────────────────────────────────────────────────────────────────────────────────


@pytest.mark.install
def test_the_webmail_answers_its_name_over_https_with_hsts_and_401_until_sign_in(install):
    answer = install.curl(f"https://{WEBMAIL}/api/accounts", at=install.outside, headers=["Sec-Fetch-Site: same-origin"])
    assert answer.exit == 0 and answer.status == 401, answer
    assert answer.headers.get("strict-transport-security", "").startswith("max-age="), answer.headers


@pytest.mark.install
def test_the_webmail_over_http_is_sent_to_https(install):
    answer = install.curl(f"http://{WEBMAIL}/inbox", at=install.outside)
    assert answer.status == 308 and answer.headers["location"] == f"https://{WEBMAIL}/inbox", answer


@pytest.mark.install
def test_a_rebound_host_is_refused_by_mailmind(install):
    answer = install.curl("http://127.0.0.1:8721/", headers=["Host: rebound.example.test"])
    assert answer.status == 403, answer


@pytest.mark.install
def test_a_host_other_than_the_connection_s_name_gets_421(install):
    for host in ("rebound.example.test", MAIL):
        answer = install.curl(f"https://{WEBMAIL}/", at=install.outside, headers=[f"Host: {host}"])
        assert answer.status == 421, (host, answer)


@pytest.mark.install
def test_an_unknown_name_fails_the_handshake_and_gets_421_over_http(install):
    assert install.curl("https://unknown.example.test/", at=install.outside).exit == 35
    assert install.curl("http://unknown.example.test/", at=install.outside).status == 421


@pytest.mark.install
def test_stalwart_s_issuer_is_its_public_name(install):
    answer = install.curl(f"https://{MAIL}/.well-known/openid-configuration", at=install.outside)
    assert answer.status == 200, answer
    assert json.loads(answer.body)["issuer"] == f"https://{MAIL}"


# ── Registration ─────────────────────────────────────────────────────────────────────────────────────────────────

REGISTER = ["/auth/register", "/auth/register/", "//auth//register", "/AUTH/REGISTER", "/auth/%72egister",
            "/auth/register?x", "/auth/%2fregister", "/auth/./register"]


@pytest.mark.install
@pytest.mark.parametrize("name", STALWART_NAMES)
def test_registering_a_client_is_refused_at_every_spelling_and_makes_none(install, name):
    asked = json.dumps({"redirect_uris": ["https://rebound.example.test/cb"], "client_name": "not ours"})
    for path in REGISTER:
        answer = install.curl(f"https://{name}{path}", at=install.outside, method="POST", body=asked)
        assert answer.status == 403, (path, answer)
    (_, clients, _), = install.admin_jmap([["x:OAuthClient/get", {"properties": ["clientId"]}, "c"]])
    assert [client["clientId"] for client in clients["list"]] == [CLIENT_ID]


# ── Stalwart's API key, its back channel and PROXY ───────────────────────────────────────────────────────────────


@pytest.fixture
def api_key(install):
    """The Authorization header of an API key made as install.sh's is (provision.sh): read-only, honoured from
    127.0.0.1 alone. The install's own is sealed in MailMind's data, where no test reads it."""
    (_, made, _), = install.admin_jmap([["x:ApiKey/set", {"create": {"key": {
        "description": "the install's tests",
        "permissions": {"@type": "Replace",
                        "permissions": {"authenticate": True, "sysAccountGet": True, "sysAccountQuery": True}},
        "allowedIps": {"127.0.0.1/32": True}}}}, "k"]])
    key = made["created"]["key"]
    yield "authorization: Bearer " + key["secret"]
    install.admin_jmap([["x:ApiKey/set", {"destroy": [key["id"]]}, "d"]])


@pytest.mark.install
def test_the_api_key_answers_on_the_back_channel_and_nowhere_else(install, api_key):
    calls = [["x:Account/query", {"filter": {}}, "q"]]
    on_the_back_channel = install.jmap(calls, api_key)
    assert on_the_back_channel.status == 200, on_the_back_channel
    through_caddy = install.jmap(calls, api_key, url=f"https://{MAIL}/jmap/", at=install.outside)
    assert through_caddy.status in (401, 403), through_caddy
    from_outside = install.jmap(calls, api_key, url="http://mail.example.test:8080/jmap/", at=install.outside)
    assert from_outside.exit == 7, from_outside


def _listening():
    """(address, port) of every TCP socket listening on this machine."""
    found = set()
    for line in run("ss", "-ltnH").stdout.splitlines():
        local = line.split()[3]
        address, _, port = local.rpartition(":")
        found.add((address.strip("[]"), int(port)))
    return found


@pytest.mark.install
def test_the_back_channel_proxy_https_and_mailmind_listen_on_loopback_alone_and_pop3_and_sieve_nowhere(install):
    listening = _listening()
    for port in (8080, 8081, 8443, 8721):
        addresses = {address for address, at in listening if at == port}
        assert addresses == {"127.0.0.1"}, (port, addresses)
    for port in (995, 4190):
        assert not [address for address, at in listening if at == port], port


@pytest.mark.install
def test_stalwart_binds_smtp_submission_and_imap_on_every_address(install):
    listening = _listening()
    for port in (25, 465, 993):
        assert {address for address, at in listening if at == port} & {"*", "0.0.0.0", "::"}, port
    # Which program holds them, where this user may ask (CI's runner sudoes) and sees the machine's programs.
    held = run("sudo", "-n", "ss", "-ltnpH", check=False)
    for port in (25, 465, 993):
        lines = [line for line in held.stdout.splitlines() if re.search(rf":{port}\s.*users:", line)]
        assert all('"stalwart"' in line for line in lines), (port, lines)


# A PROXY v2 header claiming 203.0.113.9, the way a forger from outside would open 8081 with one: sent by a program
# of its own, since the tripwire keeps pytest on loopback.
_FORGE = """
import socket, struct, sys
header = b"\\r\\n\\r\\n\\x00\\r\\nQUIT\\n" + bytes([0x21, 0x11]) + struct.pack("!H", 12) \\
    + socket.inet_aton("203.0.113.9") + socket.inet_aton(sys.argv[1]) + struct.pack("!HH", 40000, 8081)
try:
    with socket.create_connection((sys.argv[1], 8081), timeout=5) as s:
        s.sendall(header + b"GET /healthz/live HTTP/1.1\\r\\nHost: x\\r\\n\\r\\n")
        print("connected")
except ConnectionRefusedError:
    print("refused")
"""


@pytest.mark.install
def test_a_forged_proxy_header_from_outside_cannot_reach_stalwart(install):
    done = run(sys.executable, "-I", "-c", _FORGE, install.outside)
    assert done.stdout.strip() == "refused"


@pytest.mark.install
def test_stalwart_sees_the_address_a_request_through_caddy_came_from(install):
    since = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time() - 1))
    answer = install.curl(f"https://{MAIL}/jmap/session", at=install.outside,
                          headers=[install.as_admin()])
    assert answer.status == 200, answer
    for _ in range(20):
        logged = install.compose("logs", "--no-color", "--since", since, "stalwart").stdout
        seen = [line for line in logged.splitlines() if 'listenerId = "proxied"' in line and "remoteIp" in line]
        if seen:
            break
        time.sleep(0.5)
    assert seen, "Stalwart logged nothing from the proxied listener"
    assert all(f"remoteIp = {install.outside}," in line for line in seen), seen


# ── What Caddy writes, and the recovery admin ────────────────────────────────────────────────────────────────────


@pytest.mark.install
def test_caddy_never_writes_the_code_the_callback_is_given_even_when_mailmind_is_down(install):
    canary = "x-install-canary-code"
    since = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time() - 1))
    install.curl(f"https://{WEBMAIL}/auth/callback?code={canary}&state=y", at=install.outside)
    install.compose("stop", "mailmind")
    try:
        # Caddy's error log names the request it couldn't pass on.
        answer = install.curl(f"https://{WEBMAIL}/auth/callback?code={canary}&state=y", at=install.outside)
        assert answer.status == 502, answer
    finally:
        install.compose("start", "mailmind")
        for _ in range(60):
            if install.curl("http://127.0.0.1:8721/").exit == 0:
                break
            time.sleep(0.5)
    written = install.compose("logs", "--no-color", "--since", since, "caddy").stdout
    assert "/auth/callback" in written            # the error was written, and so the test asked of it
    assert canary not in written and "code=" not in written


@pytest.mark.install
def test_the_recovery_admin_is_gone(install):
    assert not (DEPLOY / "stalwart-recovery.env").exists()
    holders = [c for c in install.containers()
               if any(v.startswith("STALWART_RECOVERY_ADMIN=") for v in install.environment(c))]
    assert holders == []
    assert install.containers()
