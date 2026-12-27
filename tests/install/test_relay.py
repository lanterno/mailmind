"""An install's mail leaving through a relay: deploy/install.sh with one in .env, and deploy/relay.sh, which changes it.

Everywhere, on stand-ins for docker, curl, openssl, flock and provision.sh: the relay is asked whether it answers before
anything is made or stopped; its password comes from a file or the terminal and is found nowhere else, not in .env, on
a command line or in what is said; relay.sh sets the relay while Stalwart stands still, and starts it again however
that ends; and the scripts pass shellcheck. What provision.sh sets on a real Stalwart, and what reaches a relay, is
tests/stalwart/test_relay.py's.

On a real install (conftest.py says where it runs), beside a relay of this test's own on the runner: relay.sh has the
install's Stalwart hand its mail to that relay, and then no longer.
"""
import os
import pathlib
import shutil
import subprocess
import time

import pytest

import stalwart as sw
from fakes.smtp_server import FakeSMTPServer
from stand_ins import caddy, program

DEPLOY = pathlib.Path(__file__).resolve().parents[2] / "deploy"
PASSWORD = "Harbour-Lantern-29"
RELAY = "relay.example.test"
RELAY_ENV = f"RELAY_HOST={RELAY}\nRELAY_USER=mail@example.test\n"

# docker, each call written down in $HOME/calls: no volume is there (a first install), and the provisioning Stalwart's
# start keeps the recovery env file it was handed (in $HOME/recovery.env).
STAND_IN_DOCKER = """#!/usr/bin/env bash
printf 'docker %s\\n' "$*" >> "$HOME/calls"
case "$*" in
  "volume inspect"*) exit 1 ;;
  "compose --profile provision up -d stalwart-provision") cp stalwart-recovery.env "$HOME/recovery.env" ;;
  *" seal "*|*"cat > /etc/stalwart/config.json"*) cat > /dev/null ;;
esac
exit 0
"""

# provision.sh: its step written down with the relay it was handed, whose password goes to a file of its own. The relay
# is refused when RELAY_EXIT says so.
STAND_IN_PROVISION = """#!/usr/bin/env bash
printf 'provision.sh %s %s\\n' "$1" "${RELAY_HOST:-}:${RELAY_PORT:-}:${RELAY_USER:-}" >> "$HOME/calls"
case "$1" in
  config-json) echo '{}' ;;
  identity) echo 'an-api-key' >&3 ;;
  relay) cat "$RELAY_PASSWORD_FILE" > "$HOME/handed"; ls -l "$RELAY_PASSWORD_FILE" | cut -c1-10 > "$HOME/mode"
         exit "${RELAY_EXIT:-0}" ;;
esac
"""

ENV = """MAIL_DOMAIN=example.test
MAIL_NAME=mail.example.test
WEBMAIL_NAME=webmail.example.test
ACME_EMAIL=ops@example.test
STALWART_ACME=off
MAILMIND_IMAGE=mailmind:test
MAILMIND_MAIL_HOST=127.0.0.1
"""


def run(*args, check=True, timeout=60, **kwargs):
    """A program's run, its output as text."""
    return subprocess.run(args, capture_output=True, text=True, check=check, timeout=timeout, **kwargs)


@pytest.mark.skipif(not shutil.which("shellcheck"), reason="shellcheck isn't installed")
@pytest.mark.parametrize("script", ["relay.sh", "stalwart/provision.sh"])
def test_the_relay_s_scripts_pass_shellcheck(script):
    done = run("shellcheck", "-x", script, cwd=DEPLOY, check=False)
    assert done.returncode == 0, done.stdout


# ── on stand-ins, which runs everywhere ──────────────────────────────────────────────────────────────────────────

class StandIn:
    """install.sh and relay.sh in a server's folder of their own, on stand-ins, with example.test's names in .env and
    the relay's password in a file."""

    def __init__(self, home):
        self.home, self.folder = home, home / "deploy"
        (self.folder / "stalwart").mkdir(parents=True)
        for script in ("install.sh", "relay.sh", "install-common.sh"):
            shutil.copy(DEPLOY / script, self.folder / script)
        program(self.folder / "stalwart" / "provision.sh", STAND_IN_PROVISION)
        self.password_file = home / "password"
        self.password_file.write_text(PASSWORD + "\n")
        self.stand_ins = home / "bin"
        self.stand_ins.mkdir()
        caddy(self.stand_ins)
        for name, text in (("docker", STAND_IN_DOCKER), ("curl", "#!/usr/bin/env bash\nprintf 200\n"),
                           ("id", "#!/usr/bin/env bash\necho 0\n"), ("chown", "#!/usr/bin/env bash\nexit 0\n"),
                           ("sleep", "#!/usr/bin/env bash\nexit 0\n"),
                           ("flock", '#!/usr/bin/env bash\nexit "${BACKUP_RUNS:-0}"\n')):
            program(self.stand_ins / name, text)

    def names(self, relay=""):
        (self.folder / ".env").write_text(ENV + relay)
        return self

    def installed(self):
        (self.folder / ".provisioned").touch()
        return self

    def run(self, script, password=True, **settings):
        environment = {"PATH": f"{self.stand_ins}{os.pathsep}{os.environ['PATH']}", "HOME": str(self.home),
                       "TMPDIR": str(self.home), "INSTALL_NONINTERACTIVE": "1",
                       **({"RELAY_PASSWORD_FILE": str(self.password_file)} if password else {}),
                       **{name: str(value) for name, value in settings.items()}}
        return subprocess.run(["bash", str(self.folder / script)], capture_output=True, text=True, timeout=60,
                              env=environment, stdin=subprocess.DEVNULL)

    def calls(self):
        calls = self.home / "calls"
        return calls.read_text().splitlines() if calls.exists() else []

    def at(self, call):
        """Where `call` stands among the calls, which must hold it once."""
        (place,) = [i for i, one in enumerate(self.calls()) if one == call]
        return place

    def touched_nothing(self):
        """Whether nothing was started, stopped, pulled or provisioned."""
        return not [call for call in self.calls()
                    if call.startswith("provision.sh ") or call.split()[:2] == ["docker", "compose"] and "version" not in call]


@pytest.fixture
def server(tmp_path):
    if not shutil.which("bash") or not shutil.which("openssl"):
        pytest.skip("the scripts need bash and openssl")
    return StandIn(tmp_path)


STOPPED, STARTED = "docker compose stop -t 60 stalwart", "docker compose start stalwart"
PROVISIONING = "docker compose --profile provision up -d stalwart-provision"


def test_an_install_sets_the_relay_env_names_before_stalwart_starts(server):
    done = server.names(RELAY_ENV).run("install.sh")
    assert done.returncode == 0, done.stderr
    relay = server.at(f"provision.sh relay {RELAY}:587:mail@example.test")
    assert server.at("provision.sh network ::") < relay < server.at("docker compose up -d")
    # The relay was asked first, by its name, after STARTTLS.
    asked = next(i for i, call in enumerate(server.calls()) if call.startswith("openssl s_client"))
    assert asked < server.at(PROVISIONING)
    assert f"-connect {RELAY}:587 -starttls smtp" in server.calls()[asked]
    assert f"-verify_hostname {RELAY}" in server.calls()[asked]


def test_an_install_with_no_relay_sets_none_and_asks_for_no_password(server):
    done = server.names().run("install.sh", password=False)
    assert done.returncode == 0, done.stderr
    assert not [call for call in server.calls() if call.startswith(("provision.sh relay", "openssl"))]


@pytest.mark.parametrize("script", ["install.sh", "relay.sh"])
def test_the_password_goes_to_provision_sh_in_a_file_and_nowhere_else(server, script):
    server.names(RELAY_ENV)
    if script == "relay.sh":
        server.installed()
    done = server.run(script)
    assert done.returncode == 0, done.stderr
    assert (server.home / "handed").read_text() == PASSWORD + "\n"
    assert (server.home / "mode").read_text().strip() == "-rw-------"
    assert PASSWORD not in done.stdout + done.stderr + "\n".join(server.calls())
    (server.home / "handed").unlink()
    holds = [path for path in server.home.rglob("*") if path.is_file() and PASSWORD in path.read_text(errors="replace")]
    assert holds == [server.password_file]


@pytest.mark.parametrize("script", ["install.sh", "relay.sh"])
@pytest.mark.parametrize("relay, settings, said", [
    (RELAY_ENV, {"RELAY_DOWN": 1}, f"didn't answer at {RELAY} on port 587"),
    (RELAY_ENV, {"password": False}, "RELAY_PASSWORD_FILE"),
    (RELAY_ENV, {"RELAY_PASSWORD_FILE": "/nowhere"}, "RELAY_PASSWORD_FILE"),
    (f"RELAY_HOST={RELAY}\n", {}, "RELAY_USER"),
    (RELAY_ENV + "RELAY_PORT=0\n", {}, "RELAY_PORT"),
    ("RELAY_HOST=192.0.2.5\nRELAY_USER=mail\n", {}, "RELAY_HOST"),
], ids=["no answer", "no password", "no such file", "no user", "no port", "no name"])
def test_a_relay_that_can_t_be_used_stops_either_script_before_anything_is_touched(server, script, relay, settings, said):
    server.names(relay)
    if script == "relay.sh":
        server.installed()
    done = server.run(script, **settings)
    assert done.returncode == 1, done.stdout
    assert said in done.stderr
    assert server.touched_nothing(), server.calls()


def test_relay_sh_sets_the_relay_while_stalwart_stands_still(server):
    done = server.names(RELAY_ENV + "RELAY_PORT=465\n").installed().run("relay.sh")
    assert done.returncode == 0, done.stderr
    assert server.at(STOPPED) < server.at(PROVISIONING) < server.at(f"provision.sh relay {RELAY}:465:mail@example.test") \
        < server.at(STARTED)
    # TLS from the first byte on 465.
    (asked,) = [call for call in server.calls() if call.startswith("openssl s_client")]
    assert "-starttls" not in asked
    # In recovery mode, whose admin is gone once it is done.
    assert "STALWART_RECOVERY_MODE=1" in (server.home / "recovery.env").read_text()
    assert not (server.folder / "stalwart-recovery.env").exists()
    assert f"leaves through {RELAY}" in done.stdout


def test_relay_sh_with_no_relay_in_env_has_stalwart_send_directly(server):
    done = server.names().installed().run("relay.sh", password=False)
    assert done.returncode == 0, done.stderr
    assert server.at(STOPPED) < server.at("provision.sh direct ::") < server.at(STARTED)
    assert "on port 25" in done.stdout


def test_relay_sh_starts_stalwart_again_when_the_relay_is_refused(server):
    done = server.names(RELAY_ENV).installed().run("relay.sh", RELAY_EXIT=5)
    assert done.returncode == 1
    assert server.at(STOPPED) < server.at(STARTED)
    assert not (server.folder / "stalwart-recovery.env").exists()


def test_relay_sh_leaves_a_running_backup_alone(server):
    done = server.names(RELAY_ENV).installed().run("relay.sh", BACKUP_RUNS=1)
    assert done.returncode == 1
    assert "a backup is running" in done.stderr
    assert server.touched_nothing(), server.calls()


def test_relay_sh_needs_an_install(server):
    done = server.names(RELAY_ENV).run("relay.sh")
    assert done.returncode == 1
    assert "no finished install" in done.stderr
    assert server.touched_nothing(), server.calls()


@pytest.mark.skipif(not shutil.which("openssl") or not shutil.which("timeout"), reason="needs openssl and timeout")
def test_a_relay_answers_only_with_a_certificate_for_its_name_that_is_vouched_for(tmp_path):
    """install-common.sh's question, asked of the fake relay by the real openssl."""
    def answers(relay, trusting):
        authority = tmp_path / "authority.pem"
        authority.write_bytes(trusting.cert_pem.bytes())
        asked = (f'EXIT_FAILED=1; fail() {{ shift; echo "$*" >&2; exit 1; }}; . "{DEPLOY / "install-common.sh"}"; '
                 f'relay_host=localhost; relay_port={relay.port}; relay_answers')
        done = run("bash", "-c", asked, check=False, env={"PATH": os.environ["PATH"], "SSL_CERT_FILE": str(authority)})
        assert done.returncode == 0 or "Nothing was changed" in done.stderr, done.stderr
        return done.returncode == 0

    with FakeSMTPServer(names=("localhost",)) as relay, FakeSMTPServer(names=(RELAY,)) as another:
        assert answers(relay, trusting=relay.ca)
        assert not answers(relay, trusting=another.ca)
        assert not answers(another, trusting=another.ca)
    assert not answers(relay, trusting=relay.ca), "nothing listens there any more"


# ── on a real install ────────────────────────────────────────────────────────────────────────────────────────────

def _env_with(relay):
    """deploy/.env with the lines `relay` in place of any relay it names."""
    kept = [line for line in run("sudo", "cat", str(DEPLOY / ".env")).stdout.splitlines() if not line.startswith("RELAY_")]
    run("sudo", "tee", str(DEPLOY / ".env"), input="\n".join(kept) + "\n" + relay)


def _relay_sh(*settings):
    done = run("sudo", *settings, str(DEPLOY / "relay.sh"), check=False, timeout=240)
    assert done.returncode == 0, done.stdout + done.stderr
    return done


def _route(install):
    """The route Stalwart's rules give mail for other servers."""
    (_, rules, _), = install.admin_jmap([["x:MtaOutboundStrategy/get", {"ids": ["singleton"]}, "s"]])
    return rules["list"][0]["route"]["else"]


@pytest.mark.install
def test_relay_sh_has_the_install_hand_its_mail_to_a_relay_and_then_no_longer(install, tmp_path):
    """The relay's certificate is from an authority of this test's own, which the script is told to trust and Stalwart
    isn't: Stalwart goes to the relay, and leaves without giving it the password."""
    assert os.geteuid() != 0, "run as the runner's user: relay.sh is asked of sudo, as our team would"
    stalwart = install.stalwart()
    for name, (full_name, secret) in sw.PEOPLE.items():
        if stalwart.account_id(name) is None:
            stalwart.create_account(name, secret, full_name)
    password, authority = tmp_path / "password", tmp_path / "relay-ca.pem"
    password.write_text(PASSWORD + "\n")
    with FakeSMTPServer(names=(RELAY,)) as relay:
        authority.write_bytes(relay.ca.cert_pem.bytes())
        try:
            _env_with(f"{RELAY_ENV}RELAY_PORT={relay.port}\n")
            done = _relay_sh(f"RELAY_PASSWORD_FILE={password}", f"SSL_CERT_FILE={authority}")
            assert PASSWORD not in done.stdout + done.stderr
            assert _route(install) == "'relay'"
            asked = len(relay.commands_for("STARTTLS"))         # the script's own question
            assert asked == 1
            stalwart.deliver("ada", "lin@elsewhere.example.test", "To another server")
            deadline = time.monotonic() + 60
            while len(relay.commands_for("STARTTLS")) == asked:
                assert time.monotonic() < deadline, "Stalwart never went to the relay"
                time.sleep(0.5)
            assert not relay.commands_for("AUTH") and not relay.messages
        finally:
            _env_with("")
            _relay_sh()
    assert _route(install) == "'mx'"
    assert not [name for container in install.containers() for name in install.environment(container)
                if name.startswith("STALWART_RECOVERY")]
