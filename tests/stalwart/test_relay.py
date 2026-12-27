"""An install's mail leaving through a relay, on a real Stalwart (`just test-stalwart`): provision.sh's `relay` and
`direct`, as install.sh and relay.sh run them.

The relay is the fake SMTP server (tests/fakes/smtp_server.py) on this machine, by a name Stalwart's container reaches
it at, with a certificate from an authority the harness had Stalwart trust. A firewall may drop what comes to this
machine from Docker's bridge: the tests that need the relay reached then skip, and say so, but in CI, where they fail.
"""
import contextlib
import os
import subprocess
import time

import pytest
import trustme

import stalwart as sw
from fakes.smtp_server import FakeSMTPServer

pytestmark = pytest.mark.stalwart

USER, PASSWORD = "relay-user", 'Harbour "7" \\ Lantern'
ELSEWHERE = "lin@elsewhere.example.test"
# How long a message may take to reach the relay, or to come back to be tried again after RETRY.
WITHIN = 30
RETRY = 1000    # ms


def provision(stalwart, step, **relay):
    """provision.sh's `step`, handed the relay's settings, the password in a file as a script hands it. Stalwart takes
    what it sets at its next start, or when it is `reloaded`."""
    env = {"PATH": os.environ["PATH"], "STALWART_URL": stalwart.url, "RECOVERY_CREDS_FILE": stalwart.recovery_file, **relay}
    return subprocess.run(["deploy/stalwart/provision.sh", step], cwd=sw.ROOT, env=env, capture_output=True, text=True,
                          timeout=120)


def reloaded(stalwart):
    (_, answer, _), = stalwart.admin_jmap([["x:Action/set", {"create": {"reload": {"@type": "ReloadSettings"}}}, "r"]])
    assert "reload" in answer.get("created", {}), answer


def outbound(stalwart):
    """Everything of how Stalwart sends: its routes, their TLS and its rules, each by name."""
    (_, routes, _), (_, tls, _), (_, rules, _) = stalwart.admin_jmap([
        ["x:MtaRoute/get", {}, "r"], ["x:MtaTlsStrategy/get", {}, "t"],
        ["x:MtaOutboundStrategy/get", {"ids": ["singleton"]}, "s"]])
    return {"routes": {one["name"]: one for one in routes["list"]}, "tls": {one["name"]: one for one in tls["list"]},
            "rules": rules["list"][0]}


@pytest.fixture
def relay_settings(stalwart, tmp_path):
    """What provision.sh relay is handed; once the test is done, `direct` leaves Stalwart as it was before."""
    password = tmp_path / "relay-password"
    password.write_text(PASSWORD + "\n")
    password.chmod(0o600)
    before = outbound(stalwart)
    yield {"RELAY_HOST": sw.RELAY_NAME, "RELAY_USER": USER, "RELAY_PASSWORD_FILE": str(password)}
    went = provision(stalwart, "direct")
    assert went.returncode == 0, went.stderr
    assert outbound(stalwart) == before


@contextlib.contextmanager
def sending_through(stalwart, relay_settings, **how):
    """A relay on this machine that takes USER's login, which Stalwart's container reaches and hands its mail to."""
    with FakeSMTPServer(host=stalwart.host_address, names=(sw.RELAY_NAME,), **how) as relay:
        relay.add_user(USER, PASSWORD)
        reached = subprocess.run(["docker", "exec", stalwart.container, "timeout", "5", "bash", "-c",
                                  f"exec 3<> /dev/tcp/{sw.RELAY_NAME}/{relay.port}"], capture_output=True, timeout=30)
        if reached.returncode != 0:
            why = "Stalwart's container can't reach this machine: its firewall drops what comes from Docker's bridge"
            pytest.fail(why) if os.environ.get("CI") else pytest.skip(why)
        went = provision(stalwart, "relay", **relay_settings, RELAY_PORT=str(relay.port))
        assert went.returncode == 0, went.stderr
        assert PASSWORD not in went.stdout + went.stderr
        reloaded(stalwart)
        yield relay


def trusted(stalwart):
    """The authority the harness had Stalwart trust."""
    with open(stalwart.relay_ca_file, "rb") as f:
        pem = f.read()
    return trustme.CA.from_pem(cert_bytes=pem, private_key_bytes=pem)


def wait_for(what, check):
    deadline = time.monotonic() + WITHIN
    while not check():
        assert time.monotonic() < deadline, f"{what} didn't happen within {WITHIN} s"
        time.sleep(0.2)


@pytest.fixture
def tried_again_soon(stalwart):
    """Mail for other servers tried again after RETRY, where Stalwart waits two minutes, once it is reloaded."""
    (_, found, _), = stalwart.admin_jmap([["x:MtaDeliverySchedule/get", {"properties": ["name", "retry"]}, "g"]])
    remote = next(one for one in found["list"] if one["name"] == "remote")

    def retry(how):
        (_, answer, _), = stalwart.admin_jmap([
            ["x:MtaDeliverySchedule/set", {"update": {remote["id"]: {"retry": how}}}, "s"]])
        assert not answer.get("notUpdated"), answer
    retry({"@type": "Custom", "intervals": {"0": {"duration": RETRY}}})
    yield
    retry(remote["retry"])


def test_mail_for_other_servers_goes_to_the_relay_signed_in_and_the_install_s_own_stays(stalwart, relay_settings):
    with sending_through(stalwart, relay_settings, ca=trusted(stalwart)) as relay:
        stalwart.deliver("ada", "bob", "To the next desk")
        stalwart.deliver("ada", ELSEWHERE, "To another server")
        wait_for("the message at the relay", lambda: relay.messages)
        (handed,) = relay.messages
        assert (handed.user, handed.mail_from, handed.rcpts) == (USER, sw.address("ada"), [ELSEWHERE])
        assert b"Subject: To another server" in handed.data
        assert not any(sw.address("bob") in command["line"] for command in relay.commands)


def test_a_relay_whose_certificate_nobody_vouches_for_is_never_given_the_password(stalwart, relay_settings,
                                                                                  tried_again_soon):
    # Stalwart's own rule takes any certificate at a message's second try: the relay's must not.
    with sending_through(stalwart, relay_settings) as relay:
        stalwart.deliver("ada", ELSEWHERE, "To an impostor")
        wait_for("three tries", lambda: len(relay.commands_for("STARTTLS")) >= 3)
        assert not relay.commands_for("AUTH") and not relay.messages


def test_a_relay_that_offers_no_tls_is_never_given_the_password(stalwart, relay_settings):
    with sending_through(stalwart, relay_settings, hides_starttls=True) as relay:
        stalwart.deliver("ada", ELSEWHERE, "In the clear")
        wait_for("Stalwart at the relay", lambda: relay.commands_for("EHLO"))
        time.sleep(2)
        assert not relay.commands_for("AUTH") and not relay.messages


def test_a_relay_set_again_takes_the_new_settings_in_place_of_the_old(stalwart, relay_settings):
    before = outbound(stalwart)
    assert provision(stalwart, "relay", **relay_settings).returncode == 0
    first = outbound(stalwart)["routes"]["relay"]
    assert (first["host"], first["port"], first["implicitTls"]) == (sw.RELAY_NAME, 587, False)
    again = {**relay_settings, "RELAY_HOST": "smtp.relay.example.test", "RELAY_USER": "someone-else", "RELAY_PORT": "465"}
    assert provision(stalwart, "relay", **again).returncode == 0
    now = outbound(stalwart)
    assert set(now["routes"]) == set(before["routes"]) | {"relay"} and set(now["tls"]) == set(before["tls"]) | {"relay"}
    route = now["routes"]["relay"]
    assert (route["id"], route["host"], route["port"]) == (first["id"], "smtp.relay.example.test", 465)
    # TLS from the first byte on 465, and the certificate checked on either port.
    assert route["implicitTls"] is True and route["allowInvalidCerts"] is False
    assert route["auth"]["username"] == "someone-else" and PASSWORD not in str(now)
    assert now["tls"]["relay"]["startTls"] == "require" and now["tls"]["relay"]["allowInvalidCerts"] is False


@pytest.mark.parametrize("wrong", [{"RELAY_HOST": ""}, {"RELAY_USER": ""}, {"RELAY_PORT": "smtp"},
                                   {"RELAY_PASSWORD_FILE": "/nowhere"}, {"RELAY_HOST": "relay example.test"}])
def test_a_relay_that_isn_t_all_there_changes_nothing(stalwart, relay_settings, wrong):
    before = outbound(stalwart)
    went = provision(stalwart, "relay", **{**relay_settings, **wrong})
    assert went.returncode == 3, went.stderr
    assert next(iter(wrong)) in went.stderr
    assert outbound(stalwart) == before
