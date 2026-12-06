"""The install's backup and its restore (deploy/backup.sh, deploy/restore.sh), as a drill.

On a real install (conftest.py says where it runs: CI's install job, whose backup.env names a folder on the runner in
place of the install's R2 bucket, and which ran install.sh again so it switched the timer on): a person's mail in
Stalwart and a snippet only MailMind keeps, backed up through systemd as the timer would, the install's volumes removed,
restore.sh run into fresh ones, and both back, with each person's database passing `db check-upgrade` and the nightly
backup switched on again.

Everywhere: the repository's password is HMAC-SHA256 of "mailmind-backup-v1" under the install key's 32 bytes, as the
scripts say, and the three scripts pass shellcheck.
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

DEPLOY = pathlib.Path(__file__).resolve().parents[2] / "deploy"
SESSION = "__Host-mm_session"
VOLUMES = [f"mailmind_{volume}" for volume in ("stalwart-etc", "stalwart-data", "mailmind-data")]
SCRIPTS = ["backup.sh", "restore.sh", "backup-common.sh"]
# How long mail sent to a person may take to be listed in their webmail.
LISTED_WITHIN = 300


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
        r = browser.get(f"/api/messages?account={sw.address(name)}&folder=INBOX&limit=500")
        assert r.status == 200, r
        if subject in {item["subject"] for item in r.json["items"]}:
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

    restored = run("sudo", str(DEPLOY / "restore.sh"), check=False, timeout=1200)
    assert restored.returncode == 0, restored.stdout + restored.stderr
    assert "Databases put back from their snapshots: " in restored.stdout
    # The restore switched the nightly backup on again.
    assert run("systemctl", "is-enabled", "mailmind-backup.timer", check=False).stdout.strip() == "enabled"
    checked = install.compose("run", "--rm", "--no-deps", "-T", "mailmind", "db", "check-upgrade", "--all-people",
                              check=False)
    assert checked.returncode == 0, checked.stdout + checked.stderr

    # Stalwart's mail is back in its own store, and MailMind's: ada signs in again (sessions were in memory) and finds
    # her snippet, which only her database held, and the message.
    assert _in_stalwart(stalwart, "ada", subject)
    ada = _signed_in(install, "ada", time.monotonic() + 180)
    assert _snippets(ada).get(trigger) == "Kind regards, Ada"
    _listed(ada, "ada", subject, time.monotonic() + LISTED_WITHIN)

