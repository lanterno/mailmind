"""The install's tests: what a customer's install shows the internet, once deploy/install.sh has made one on this Linux
machine as CI's install job does (example.test's names, STALWART_ACME=off, ci/Caddyfile.internal).

Those that reach the install are marked `install`, which a run leaves out unless it asks with `-m install`, and they
skip unless MAILMIND_INSTALL=1 says an install is here. MAILMIND_INSTALL_ADMIN_FILE names a file (0600) holding the
customer's admin as `admin:password`, which install.sh showed once and the job kept for these tests alone.

Everything that reaches the install from the machine's own outward address goes through curl or another program, as
a request from outside would: the tripwire keeps pytest's own process on loopback.
"""
import base64
import json
import os
import pathlib
import re
import shutil
import stat
import subprocess
import tempfile
from dataclasses import dataclass

import pytest

DEPLOY = pathlib.Path(__file__).resolve().parents[2] / "deploy"
# Stalwart's back channel: MailMind's, and the admin's over an SSH tunnel.
BACK_CHANNEL = "http://127.0.0.1:8080"
MAIL = "mail.example.test"
# Client registration, as a stranger would try it: every spelling Caddy and Stalwart must both refuse.
REGISTER = ["/auth/register", "/auth/register/", "//auth//register", "/AUTH/REGISTER", "/auth/%72egister",
            "/auth/register?x", "/auth/%2fregister", "/auth/./register"]


def run(*args, check=True, timeout=60, **kwargs):
    """A program's run, its output as text."""
    return subprocess.run(args, capture_output=True, text=True, check=check, timeout=timeout, **kwargs)


@dataclass(frozen=True)
class Answer:
    exit: int           # curl's: 0 when an answer came, 7 when the connection was refused, 35 when TLS failed
    status: int
    headers: dict
    body: str


@dataclass(frozen=True)
class Install:
    ca: pathlib.Path            # Caddy's own authority, which ci/Caddyfile.internal takes certificates from
    outside: str                # this machine's address on its way out, which the internet would reach it at
    admin_file: str

    def compose(self, *args, check=True):
        return run("docker", "compose", *args, check=check, cwd=DEPLOY)

    def curl(self, url, *args, at="127.0.0.1", method=None, body=None, headers=()):
        """Asks `url` with curl, its name resolved to `at` (loopback unless told; `self.outside` is as the internet
        would ask), trusting Caddy's authority."""
        host = re.match(r"https?://([^/:]+)", url).group(1)
        port = re.match(r"https?://[^/:]+:(\d+)", url)
        port = int(port.group(1)) if port else 443 if url.startswith("https:") else 80
        argv = ["curl", "-s", "--path-as-is", "--max-time", "15", "--cacert", str(self.ca),
                "--resolve", f"{host}:{port}:{at}", "-D", "-", "-o", "-", "-w", "\n%{http_code}"]
        if method:
            argv += ["-X", method]
        if body is not None:
            argv += ["--data-binary", "@-", "-H", "content-type: application/json"]
        # The headers, credentials among them, from a file of the test's own: never on curl's command line.
        with tempfile.NamedTemporaryFile("w", suffix=".headers") as sent:
            sent.write("".join(f"{header}\n" for header in headers))
            sent.flush()
            done = run(*argv, "-H", f"@{sent.name}", *args, url, check=False, input=body)
        # Text mode reads curl's \r\n as \n.
        out, _, status = done.stdout.rpartition("\n")
        head, _, text = out.partition("\n\n")
        fields = {}
        for line in head.split("\n")[1:]:
            key, _, value = line.partition(":")
            fields[key.strip().lower()] = value.strip()
        return Answer(done.returncode, int(status or 0), fields, text)

    def as_admin(self):
        """The customer's admin's Authorization header."""
        with open(self.admin_file) as f:
            return "authorization: Basic " + base64.b64encode(f.read().strip().encode()).decode()

    def jmap(self, calls, authorization, url=BACK_CHANNEL + "/jmap/", at="127.0.0.1"):
        """A JMAP request of `calls` ([method, args, tag] each), by default on Stalwart's back channel as this machine
        reaches it. Through curl: the tripwire keeps pytest off 8080, a port model servers use."""
        asked = json.dumps({"using": ["urn:ietf:params:jmap:core", "urn:stalwart:jmap"], "methodCalls": calls})
        return self.curl(url, at=at, method="POST", body=asked, headers=[authorization])

    def admin_jmap(self, calls):
        """The method answers to `calls`, asked as the customer's admin on the back channel."""
        answer = self.jmap(calls, self.as_admin())
        assert answer.status == 200, answer
        return json.loads(answer.body)["methodResponses"]

    def containers(self):
        """Every container of the install's, by id."""
        return run("docker", "ps", "-aq", "--filter", "label=com.docker.compose.project=mailmind").stdout.split()

    def environment(self, container):
        return json.loads(run("docker", "inspect", "-f", "{{json .Config.Env}}", container).stdout) or []

    def register(self, name):
        """(path, answer) for each spelling of OAuth client registration (REGISTER) posted to `name` from outside."""
        asked = json.dumps({"redirect_uris": ["https://rebound.example.test/cb"], "client_name": "not ours"})
        return [(path, self.curl(f"https://{name}{path}", at=self.outside, method="POST", body=asked))
                for path in REGISTER]

    def client_ids(self):
        """The OAuth clients Stalwart knows, by id."""
        (_, clients, _), = self.admin_jmap([["x:OAuthClient/get", {"properties": ["clientId"]}, "c"]])
        return [client["clientId"] for client in clients["list"]]

    def api_key_asked(self, api_key):
        """(on the back channel, through Caddy, on the back channel's port from outside): the answers to one JMAP
        request made with the API key header `api_key` each way."""
        calls = [["x:Account/query", {"filter": {}}, "q"]]
        return (self.jmap(calls, api_key),
                self.jmap(calls, api_key, url=f"https://{MAIL}/jmap/", at=self.outside),
                self.jmap(calls, api_key, url=f"http://{MAIL}:8080/jmap/", at=self.outside))


def _outside():
    """The address this machine's packets leave from: a route lookup, which sends nothing."""
    route = run("ip", "-4", "-o", "route", "get", "192.0.2.1").stdout
    return re.search(r"\bsrc (\S+)", route).group(1)


@pytest.fixture(scope="session")
def install(tmp_path_factory):
    if os.environ.get("MAILMIND_INSTALL") != "1":
        pytest.skip("no install here: CI's install job makes one (deploy/install.sh) and sets MAILMIND_INSTALL=1")
    ca = tmp_path_factory.mktemp("install") / "caddy-root.crt"
    found = run("docker", "compose", "exec", "-T", "caddy", "cat", "/data/caddy/pki/authorities/local/root.crt",
                cwd=DEPLOY)
    ca.write_text(found.stdout)
    return Install(ca=ca, outside=_outside(), admin_file=os.environ["MAILMIND_INSTALL_ADMIN_FILE"])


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


# ── install.sh on stand-ins, which runs everywhere ───────────────────────────────────────────────────────────────

# docker: every call answers 0 but those a test names, and reads what it is handed. No volume is there (a first
# install), and the seal ends with SEAL_EXIT.
STAND_IN_DOCKER = """#!/usr/bin/env bash
case "$*" in
  "volume inspect"*) exit 1 ;;
  "ps "*) exit 0 ;;
  *" seal stalwart-api-key"*) cat > /dev/null; exit "${SEAL_EXIT:-0}" ;;
  *" seal "*|*"cat > /etc/stalwart/config.json"*) cat > /dev/null; exit 0 ;;
esac
exit 0
"""

# provision.sh: the config, an API key on descriptor 3, and the listeners ending with NETWORK_EXIT.
STAND_IN_PROVISION = """#!/usr/bin/env bash
case "$1" in
  config-json) echo '{}' ;;
  identity) printf '%s' "${WEBMAIL_FROM:-}" > "$HOME/webmail-from"; echo 'an-api-key' >&3 ;;
  network) exit "${NETWORK_EXIT:-0}" ;;
esac
"""

# This server's addresses, and what its mail server's name resolves to, from the documentation ranges.
STAND_IN_HOSTNAME = """#!/usr/bin/env bash
[ "$1" = -I ] && echo '192.0.2.10 2001:db8::10 '
"""
STAND_IN_GETENT = """#!/usr/bin/env bash
[ "$1 $2" = "ahosts mail.example.test" ] || exit 2
printf '%s\\n' '198.51.100.7    STREAM mail.example.test' '198.51.100.7    DGRAM' '192.0.2.10      STREAM'
"""

STAND_IN_ENV = """MAIL_DOMAIN=example.test
MAIL_NAME=mail.example.test
WEBMAIL_NAME=webmail.example.test
ACME_EMAIL=ops@example.test
STALWART_ACME=off
MAILMIND_IMAGE=mailmind:test
"""


def _program(path, text):
    path.write_text(text)
    path.chmod(path.stat().st_mode | stat.S_IXUSR)


@dataclass(frozen=True)
class StandInInstall:
    folder: pathlib.Path        # a copy of deploy/install.sh, beside a stand-in provision.sh and its .env
    stand_ins: pathlib.Path     # docker, curl, id (root) and chown, first on PATH
    home: pathlib.Path

    @property
    def env(self):
        return self.folder / ".env"

    def run(self, **codes):
        """install.sh run as CI's job runs it, asking nothing; `codes` are the stand-ins' exit codes, by name."""
        environment = {
            "PATH": f"{self.stand_ins}{os.pathsep}{os.environ['PATH']}",
            "HOME": str(self.home),
            "TMPDIR": str(self.home),
            "INSTALL_NONINTERACTIVE": "1",
            **{name: str(code) for name, code in codes.items()},
        }
        return subprocess.run(["bash", str(self.folder / "install.sh")], capture_output=True, text=True, timeout=60,
                              env=environment, stdin=subprocess.DEVNULL)


@pytest.fixture
def stand_in_install(tmp_path):
    """deploy/install.sh on stand-ins for docker and provision.sh, with example.test's names in its .env."""
    if not shutil.which("bash") or not shutil.which("openssl"):
        pytest.skip("install.sh needs bash and openssl")
    folder = tmp_path / "deploy"
    (folder / "stalwart").mkdir(parents=True)
    shutil.copy(DEPLOY / "install.sh", folder / "install.sh")
    _program(folder / "stalwart" / "provision.sh", STAND_IN_PROVISION)
    (folder / ".env").write_text(STAND_IN_ENV)
    stand_ins = tmp_path / "bin"
    stand_ins.mkdir()
    _program(stand_ins / "docker", STAND_IN_DOCKER)
    _program(stand_ins / "curl", "#!/usr/bin/env bash\nprintf 200\n")
    _program(stand_ins / "id", "#!/usr/bin/env bash\necho 0\n")
    _program(stand_ins / "chown", "#!/usr/bin/env bash\nexit 0\n")
    _program(stand_ins / "hostname", STAND_IN_HOSTNAME)
    _program(stand_ins / "getent", STAND_IN_GETENT)
    return StandInInstall(folder=folder, stand_ins=stand_ins, home=tmp_path)
