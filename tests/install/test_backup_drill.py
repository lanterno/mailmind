"""The install's backup and its restore (deploy/backup.sh, deploy/restore.sh), as a drill.

On a real install (conftest.py says where it runs: CI's install job, whose backup.env names a folder on the runner in
place of the install's R2 bucket, and which ran install.sh again so it switched the timer on): a person's mail in
Stalwart and a snippet only MailMind keeps, backed up through systemd as the timer would, the install's volumes removed,
restore.sh run into fresh ones, and both back, with each person's database passing `db check-upgrade`, the nightly
backup switched on again, .env kept as the version the next update goes back to, and an address of the server the
backup was taken on gone from Stalwart's allowed list.

Everywhere: the repository's password is HMAC-SHA256 of "mailmind-backup-v1" under the install key's 32 bytes, as the
scripts say, and the three scripts pass shellcheck; and restore.sh, on stand-ins for docker, curl and provision.sh,
puts this server's addresses on the restored Stalwart's allowed list before anything starts, through a provisioning
Stalwart in recovery mode whose recovery admin is gone once it is done; and once the install is back, keeps .env as the
version the next update goes back to, and switches the nightly backup and the watch on; and says so when Caddy shows no
certificate for the webmail.
"""
import hashlib
import hmac
import os
import pathlib
import secrets
import shutil
import stat
import subprocess
import time

import pytest

import stalwart as sw
from stand_ins import caddy, program

DEPLOY = pathlib.Path(__file__).resolve().parents[2] / "deploy"
SESSION = "__Host-mm_session"
VOLUMES = [f"mailmind_{volume}" for volume in ("stalwart-etc", "stalwart-data", "mailmind-data")]
SCRIPTS = ["backup.sh", "restore.sh", "backup-common.sh"]
# How long mail sent to a person may take to be listed in their webmail.
LISTED_WITHIN = 300
# The reason install.sh puts the webmail's addresses on Stalwart's allowed list with (provision.sh), and an address of
# the server a backup was taken on, from the documentation ranges.
WEBMAIL_REASON = "MailMind's webmail"
OLD_SERVER = "192.0.2.99"


def run(*args, check=True, timeout=60):
    """A program's run, its output as text."""
    return subprocess.run(args, capture_output=True, text=True, check=check, timeout=timeout)


# ── everywhere ─────────────────────────────────────────────────────────────────────────────────────────────────────

@pytest.mark.skipif(not shutil.which("bash") or not shutil.which("openssl"), reason="needs bash and openssl")
def test_the_repository_s_password_is_hmac_sha256_of_its_context_under_the_install_key(tmp_path):
    key = bytes(range(32))
    (tmp_path / "install-key").write_text(key.hex() + "\n")
    done = subprocess.run(["bash", "-c", f'. "{DEPLOY / "backup-common.sh"}" && backup_password password'],
                          cwd=tmp_path, capture_output=True, text=True, timeout=30)
    assert done.returncode == 0, done.stderr
    written = tmp_path / "password"
    assert written.read_text() == hmac.new(key, b"mailmind-backup-v1", hashlib.sha256).hexdigest()
    assert stat.S_IMODE(written.stat().st_mode) == 0o600
    # Nothing of it is said.
    assert done.stdout == "" and done.stderr == ""


@pytest.mark.skipif(not shutil.which("bash") or not shutil.which("openssl"), reason="needs bash and openssl")
def test_an_install_key_that_isn_t_one_makes_no_password(tmp_path):
    (tmp_path / "install-key").write_text("not a key\n")
    done = subprocess.run(["bash", "-c", f'. "{DEPLOY / "backup-common.sh"}" && backup_password password'],
                          cwd=tmp_path, capture_output=True, text=True, timeout=30)
    assert done.returncode != 0
    assert not (tmp_path / "password").exists()


@pytest.mark.skipif(not shutil.which("shellcheck"), reason="shellcheck isn't installed")
@pytest.mark.parametrize("script", SCRIPTS)
def test_the_backup_scripts_pass_shellcheck(script):
    done = subprocess.run(["shellcheck", "-x", script], cwd=DEPLOY, capture_output=True, text=True, timeout=60)
    assert done.returncode == 0, done.stdout


# ── restore.sh on stand-ins ───────────────────────────────────────────────────────────────────────────────────────────

# docker, each call written down in $HOME/calls: none of the install's volumes is here, the provisioning Stalwart's
# start keeps the recovery env file it was handed (in $HOME/recovery.env), and the rest answers 0.
STAND_IN_DOCKER = """#!/usr/bin/env bash
printf 'docker %s\\n' "$*" >> "$HOME/calls"
case "$*" in
  "volume inspect"*) exit 1 ;;
  "ps "*) exit 0 ;;
  "compose --profile provision up -d stalwart-provision") cp stalwart-recovery.env "$HOME/recovery.env" ;;
  *"--entrypoint sh mailmind"*) cat > /dev/null; echo 'Databases put back from their snapshots: 1.' ;;
esac
exit 0
"""

# provision.sh: written down with what it was handed, and whether its recovery admin's file was the owner's alone.
STAND_IN_PROVISION = """#!/usr/bin/env bash
mode=$(ls -l "$RECOVERY_CREDS_FILE" | cut -c1-10)
printf 'provision.sh %s %s %s %s\\n' "$1" "$STALWART_URL" "$WEBMAIL_FROM" "$mode" >> "$HOME/calls"
"""

# backup-common.sh: restic answers, and the timer is switched on in words alone.
STAND_IN_BACKUP_COMMON = """# shellcheck shell=bash
BACKUP_HOST=mailmind
backup_run_folder() { mktemp -d "$HOME/run.XXXXXX"; }
backup_password() { : > "$1"; }
backup_restic() { shift 2; printf 'restic %s\\n' "$*" >> "$HOME/calls"; }
backup_timer_on() { echo 'backup timer on' >> "$HOME/calls"; }
"""

# install-common.sh as it is, but for the watch, switched on in words alone (its units are install.sh's to write).
STAND_IN_INSTALL_COMMON = """# shellcheck shell=bash
. ./install-common.real.sh
watch_on() { echo 'watch on' >> "$HOME/calls"; }
"""

# This server's addresses, and what its mail server's name resolves to, from the documentation ranges: none of them
# the server's the backup was taken on.
STAND_IN_HOSTNAME = """#!/usr/bin/env bash
[ "$1" = -I ] && echo '192.0.2.10 2001:db8::10 '
"""
STAND_IN_GETENT = """#!/usr/bin/env bash
[ "$1 $2" = "ahosts mail.example.test" ] || exit 2
printf '%s\\n' '198.51.100.7    STREAM mail.example.test' '192.0.2.10      STREAM'
"""

RESTORE_ENV = """MAIL_DOMAIN=example.test
MAIL_NAME=mail.example.test
WEBMAIL_NAME=webmail.example.test
ACME_EMAIL=ops@example.test
MAILMIND_IMAGE=mailmind:test
MAILMIND_MAIL_HOST=mail.example.test
STALWART_PROVISION_PORT=18081
"""


class StandInRestore:
    """A copy of deploy/restore.sh and install-common.sh in a new server's folder, with the install's .env, backup.env
    and install key and no .env.previous, on stand-ins for docker, curl, provision.sh, backup-common.sh, the watch's
    timer and this server's addresses."""

    def __init__(self, tmp_path):
        self.home = tmp_path
        self.folder = tmp_path / "deploy"
        (self.folder / "stalwart").mkdir(parents=True)
        shutil.copy(DEPLOY / "restore.sh", self.folder / "restore.sh")
        shutil.copy(DEPLOY / "install-common.sh", self.folder / "install-common.real.sh")
        (self.folder / "install-common.sh").write_text(STAND_IN_INSTALL_COMMON)
        program(self.folder / "stalwart" / "provision.sh", STAND_IN_PROVISION)
        (self.folder / "backup-common.sh").write_text(STAND_IN_BACKUP_COMMON)
        (self.folder / ".env").write_text(RESTORE_ENV)
        (self.folder / "backup.env").write_text("RESTIC_REPOSITORY=/var/tmp/repo\n")
        (self.folder / "install-key").write_text("0" * 64 + "\n")
        self.stand_ins = tmp_path / "bin"
        self.stand_ins.mkdir()
        program(self.stand_ins / "docker", STAND_IN_DOCKER)
        program(self.stand_ins / "curl", "#!/usr/bin/env bash\nprintf 200\n")
        caddy(self.stand_ins)
        program(self.stand_ins / "id", "#!/usr/bin/env bash\necho 0\n")
        program(self.stand_ins / "sleep", "#!/usr/bin/env bash\nexit 0\n")
        program(self.stand_ins / "hostname", STAND_IN_HOSTNAME)
        program(self.stand_ins / "getent", STAND_IN_GETENT)

    def run(self, **settings):
        environment = {"PATH": f"{self.stand_ins}{os.pathsep}{os.environ['PATH']}", "HOME": str(self.home),
                       "TMPDIR": str(self.home), **{name: str(value) for name, value in settings.items()}}
        return subprocess.run(["bash", str(self.folder / "restore.sh")], capture_output=True, text=True, timeout=60,
                              env=environment, stdin=subprocess.DEVNULL)

    def calls(self):
        calls = self.home / "calls"
        return calls.read_text().splitlines() if calls.exists() else []

    def called(self, prefix):
        """The index of the first call that starts with `prefix`, or None."""
        return next((i for i, call in enumerate(self.calls()) if call.startswith(prefix)), None)


@pytest.fixture
def restore(tmp_path):
    if not shutil.which("bash") or not shutil.which("openssl"):
        pytest.skip("restore.sh needs bash and openssl")
    return StandInRestore(tmp_path)


def test_a_restore_puts_this_server_s_addresses_on_stalwart_s_allowed_list_before_anything_starts(restore):
    done = restore.run()
    assert done.returncode == 0, done.stderr
    allowed = [call for call in restore.calls() if call.startswith("provision.sh ")]
    # This server's addresses and those its mail server's name resolves to, each once, beside loopback, from a recovery
    # admin's file that is the owner's alone.
    assert allowed == ["provision.sh allowed http://127.0.0.1:18081 "
                       "127.0.0.1/32,192.0.2.10/32,2001:db8::10/128,198.51.100.7/32 -rw-------"]
    order = [restore.called(step) for step in ("restic restore", "docker compose run --rm --no-deps -T mailmind db",
                                               "docker compose --profile provision up -d stalwart-provision",
                                               "provision.sh allowed", "docker compose up -d")]
    assert None not in order and order == sorted(order), restore.calls()


def test_the_restore_s_provisioning_stalwart_runs_in_recovery_mode_and_its_recovery_admin_is_gone_after(restore):
    done = restore.run()
    assert done.returncode == 0, done.stderr
    handed = (restore.home / "recovery.env").read_text().splitlines()
    assert [line.split("=")[0] for line in handed] == [
        "STALWART_RECOVERY_ADMIN", "STALWART_RECOVERY_MODE", "STALWART_RECOVERY_MODE_BIND", "STALWART_RECOVERY_MODE_PORT"]
    assert handed[1:] == ["STALWART_RECOVERY_MODE=1", "STALWART_RECOVERY_MODE_BIND=0.0.0.0",
                          "STALWART_RECOVERY_MODE_PORT=8080"]
    assert not (restore.folder / "stalwart-recovery.env").exists()
    # Nor is its secret left in the run's folder, or said.
    assert list(restore.home.glob("run.*")) == []
    secret = handed[0].partition(":")[2]
    assert secret and secret not in done.stdout + done.stderr


def test_once_back_a_restore_keeps_env_as_the_version_an_update_goes_back_to_and_switches_the_timers_on(restore):
    assert not (restore.folder / ".env.previous").exists()
    done = restore.run()
    assert done.returncode == 0, done.stderr
    # The next update finds the version that runs, and goes back to it if its own doesn't come up.
    assert (restore.folder / ".env.previous").read_text() == RESTORE_ENV
    order = [restore.called(step) for step in ("docker compose up -d", "backup timer on", "watch on")]
    assert None not in order and order == sorted(order), restore.calls()


def test_a_restore_behind_a_caddy_that_shows_no_certificate_ends_with_3_and_says_where_to_look(restore):
    done = restore.run(CADDY_DOWN=1)
    assert done.returncode == 3, done.stderr
    assert "Restored: Stalwart and MailMind answer" in done.stdout
    assert "Caddy shows no certificate for webmail.example.test on 443" in done.stdout
    # Its nightly backup and its watch, which reports Caddy from then on, are on all the same.
    assert restore.called("backup timer on") is not None and restore.called("watch on") is not None


# ── on the install ─────────────────────────────────────────────────────────────────────────────────────────────────

def _signed_in(install, name, until):
    """A browser on the install with `name` signed in through Stalwart, tried again until `until` while the install
    starts."""
    while True:
        browser = install.browser()
        try:
            back = sw.SignIn(install.stalwart()).sign_in(browser, name)
        except (OSError, AssertionError):
            back = None
        if getattr(back, "status", None) == 303 and SESSION in browser.cookies and browser.csrf:
            return browser
        assert time.monotonic() < until, f"{name} couldn't sign in: {back}"
        time.sleep(3)


def _listed(browser, name, subject, until):
    """Whether the webmail lists `subject` in `name`'s INBOX, once a refresh has synced it, by `until`."""
    while True:
        assert browser.post("/api/refresh", {}).status == 200
        if subject in {row["subject"] for row in browser.folder(sw.address(name))}:
            return
        assert time.monotonic() < until, f"{subject!r} wasn't listed for {name}"
        time.sleep(3)


def _in_stalwart(stalwart, name, subject):
    """Whether Stalwart's own store holds `subject` in `name`'s INBOX, asked over IMAP as them."""
    with stalwart.imap() as imap:
        imap.login(sw.address(name), sw.password(name))
        imap.select("INBOX", readonly=True)
        status, found = imap.search(None, "SUBJECT", f'"{subject}"')
        assert status == "OK", found
        return bool(found[0].split())


def _snippets(browser):
    r = browser.get("/api/snippets")
    assert r.status == 200, r
    return {s["trigger"]: s["text"] for s in r.json["snippets"]}


def _volumes():
    return [v for v in run("docker", "volume", "ls", "-q").stdout.split() if v in VOLUMES]


@pytest.mark.install
@pytest.mark.timeout(1800)      # beyond the suite's 300 s: two waits for mail, a backup, a build and a restore
def test_the_install_comes_back_from_its_backup_with_its_mail_and_its_people_s_data(install):
    assert os.geteuid() != 0, "run as the runner's user: the scripts are asked of sudo, as our team would"
    stalwart = install.stalwart()
    for name, (full_name, secret) in sw.PEOPLE.items():
        if stalwart.account_id(name) is None:
            stalwart.create_account(name, secret, full_name)
    # An address of the server the backup is taken on, on Stalwart's allowed list as install.sh put its own there: the
    # restore takes it off, and puts this server's there.
    install.admin_jmap([["x:AllowedIp/set", {"create": {"old": {
        "address": OLD_SERVER, "reason": WEBMAIL_REASON}}}, "s"]])
    token = secrets.token_hex(4)
    subject, trigger = f"Kept through the drill {token}", f"drill{token}"
    stalwart.deliver("bob", "ada", subject)
    ada = _signed_in(install, "ada", time.monotonic() + 120)
    _listed(ada, "ada", subject, time.monotonic() + LISTED_WITHIN)
    saved = ada.post("/api/snippets", {"verb": "save", "trigger": trigger, "text": "Kind regards, Ada"})
    assert saved.status == 200, saved
    assert _in_stalwart(stalwart, "ada", subject)

    # install.sh switched the nightly timer on, and the backup it runs works.
    assert run("systemctl", "is-enabled", "mailmind-backup.timer", check=False).stdout.strip() == "enabled"
    backed_up = run("sudo", "systemctl", "start", "mailmind-backup.service", check=False, timeout=900)
    journal = run("sudo", "journalctl", "-u", "mailmind-backup.service", "--no-pager", "--lines", "60", check=False)
    assert backed_up.returncode == 0, journal.stdout
    assert "backup: backed up" in journal.stdout, journal.stdout
    assert (DEPLOY / ".backed-up").exists()

    # Over an install that is here, a restore is refused.
    refused = run("sudo", str(DEPLOY / "restore.sh"), check=False, timeout=120)
    assert refused.returncode == 2, refused.stdout + refused.stderr
    assert sorted(_volumes()) == sorted(VOLUMES)

    # The install lost: its containers and its three volumes (Caddy's, with its authority, stay), and the nightly
    # backup's units, as a new server has none.
    install.compose("down")
    run("docker", "volume", "rm", *VOLUMES)
    assert _volumes() == []
    run("sudo", "systemctl", "disable", "--now", "mailmind-backup.timer")
    run("sudo", "rm", "-f", "/etc/systemd/system/mailmind-backup.timer", "/etc/systemd/system/mailmind-backup.service")
    run("sudo", "systemctl", "daemon-reload")
    # Nor has it a record of the version that ran, which the next update goes back to.
    run("sudo", "rm", "-f", str(DEPLOY / ".env.previous"))

    restored = run("sudo", str(DEPLOY / "restore.sh"), check=False, timeout=1200)
    assert restored.returncode == 0, restored.stdout + restored.stderr
    assert "Databases put back from their snapshots: " in restored.stdout
    # The restore switched the nightly backup on again, and kept .env as the version the next update goes back to.
    assert run("systemctl", "is-enabled", "mailmind-backup.timer", check=False).stdout.strip() == "enabled"
    assert run("sudo", "cmp", str(DEPLOY / ".env"), str(DEPLOY / ".env.previous"), check=False).returncode == 0
    checked = install.compose("run", "--rm", "--no-deps", "-T", "mailmind", "db", "check-upgrade", "--all-people",
                              check=False)
    assert checked.returncode == 0, checked.stdout + checked.stderr
    # The old server's address is gone from Stalwart's allowed list, and this one's is there (the install's webmail
    # reaches Stalwart on 127.0.0.1); the recovery admin the restore made is gone.
    (_, allowed, _), = install.admin_jmap([["x:AllowedIp/get", {"properties": ["address", "reason"]}, "g"]])
    webmail = {entry["address"] for entry in allowed["list"] if entry["reason"] == WEBMAIL_REASON}
    assert webmail == {"127.0.0.1"}, allowed
    assert not (DEPLOY / "stalwart-recovery.env").exists()

    # Stalwart's mail is back in its own store, and MailMind's: ada signs in again (sessions were in memory) and finds
    # her snippet, which only her database held, and the message.
    assert _in_stalwart(stalwart, "ada", subject)
    ada = _signed_in(install, "ada", time.monotonic() + 180)
    assert _snippets(ada).get(trigger) == "Kind regards, Ada"
    _listed(ada, "ada", subject, time.monotonic() + LISTED_WITHIN)

