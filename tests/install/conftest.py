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
import subprocess
import tempfile
from dataclasses import dataclass

import pytest

DEPLOY = pathlib.Path(__file__).resolve().parents[2] / "deploy"
# Stalwart's back channel: MailMind's, and the admin's over an SSH tunnel.
BACK_CHANNEL = "http://127.0.0.1:8080"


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
