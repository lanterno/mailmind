"""The install's watch (deploy/watch.sh) and its words (deploy/status.sh).

On a real install (conftest.py says where it runs: CI's install job, whose monitor.env sets no healthchecks.io check and
looks at certificates only once they have ended, as Caddy's own authority signs them for twelve hours): install.sh
switched the watch's timer on, and the watch finds nothing once the install has settled; with MailMind's server stopped
it reports mailmind_down, and status.sh says so in words.

Everywhere: the scripts pass shellcheck, and each code is raised on stand-ins for docker, curl and openssl, and sent to
healthchecks.io as the body of a /fail ping, or a plain ping when there is none.
"""
import json
import os
import pathlib
import shutil
import stat
import subprocess
import time

import pytest

DEPLOY = pathlib.Path(__file__).resolve().parents[2] / "deploy"
SCRIPTS = ["watch.sh", "status.sh"]
CHECK = "https://hc-ping.example.test/watch"


def healthz(**changed):
    """/healthz's body as the server writes it: json.dumps's spelling, a space after each colon and comma, which
    tests/api/test_http_healthz.py holds the server to."""
    fields = {"ok": True, "people_open": 2, "people_sync_failing": 0, "sessions": 1, "rss_kib": 40000, "threads": 30,
              "watch": []}
    return json.dumps({**fields, **changed})


HEALTHY = healthz()
# How long the install may take to settle to no codes after the job's earlier steps (a restore among them).
SETTLES_WITHIN = 240


def run(*args, check=True, timeout=60, **kwargs):
    """A program's run, its output as text."""
    return subprocess.run(args, capture_output=True, text=True, check=check, timeout=timeout, **kwargs)


@pytest.mark.skipif(not shutil.which("shellcheck"), reason="shellcheck isn't installed")
@pytest.mark.parametrize("script", SCRIPTS)
def test_the_watch_s_scripts_pass_shellcheck(script):
    done = run("shellcheck", "-x", script, cwd=DEPLOY, check=False)
    assert done.returncode == 0, done.stdout


# ── watch.sh on stand-ins, which runs everywhere ─────────────────────────────────────────────────────────────────

# docker: Stalwart running unless STALWART_STOPPED=1, PANICS panic lines in MailMind's log, and one container whose
# environment holds the recovery admin when RECOVERY_IN_ENV=1.
STAND_IN_DOCKER = """#!/usr/bin/env bash
case "$*" in
  "compose version"*) exit 0 ;;
  "info "*) exit 0 ;;
  "compose ps -q --status running stalwart") [ "${STALWART_STOPPED:-0}" = 1 ] || echo 1a2b3c ;;
  "compose logs "*)
    echo 'INFO [process] the process holds 40000 KiB in 30 threads'
    for ((i = 0; i < ${PANICS:-0}; i++)); do echo 'ERROR [panic] a thread panicked: tokio-runtime-worker at sync.rs:12: Panic'; done ;;
  "ps -aq "*) echo 1a2b3c ;;
  "inspect "*)
    echo PATH=/usr/bin
    [ "${RECOVERY_IN_ENV:-0}" = 1 ] && echo STALWART_RECOVERY_ADMIN=recovery:x
    exit 0 ;;
  *) exit 0 ;;
esac
"""

# curl: /healthz answers HEALTHZ_STATUS with HEALTHZ_BODY; a ping (its URL in a config on standard input) is written
# down in $HOME/pings as `url|body`.
STAND_IN_CURL = """#!/usr/bin/env bash
for arg in "$@"; do
  case $arg in
    */healthz) printf '%s\\n%s' "${HEALTHZ_BODY:-}" "${HEALTHZ_STATUS:-200}"; exit 0 ;;
  esac
done
url=$(sed -n 's/^url = "\\(.*\\)"$/\\1/p')
body=
while [ $# -gt 0 ]; do
  if [ "$1" = --data-raw ]; then body=$2; fi
  shift
done
printf '%s|%s\\n' "$url" "$body" >> "$HOME/pings"
"""

# openssl: a certificate on 993 and 443 (none on 443 when CADDY_DOWN=1) with CERT_LEFT seconds left, and IMAP's greeting.
STAND_IN_OPENSSL = """#!/usr/bin/env bash
case "$1" in
  s_client)
    cat > /dev/null
    case " $* " in
      *" -quiet "*) printf '* OK [CAPABILITY IMAP4rev2] Stalwart ready\\r\\n* BYE\\r\\n' ;;
      *127.0.0.1:443*) [ "${CADDY_DOWN:-0}" = 1 ] || echo 'a certificate' ;;
      *) echo 'a certificate' ;;
    esac ;;
  x509)
    if [ "$2" = -noout ]; then cat > /dev/null; [ "$4" -le "${CERT_LEFT:-99999999}" ]; else cat; fi ;;
esac
"""

# df: every file system DISK_USED percent full (10 unless said), whatever the disk of the machine running the tests holds.
STAND_IN_DF = """#!/usr/bin/env bash
echo 'Filesystem 1024-blocks Used Available Capacity Mounted on'
echo "/dev/stand-in 1000 ${DISK_USED:-10}0 0 ${DISK_USED:-10}% /"
"""

# timeout: runs what it is given, but SMTP's banner on 25, which it says itself.
STAND_IN_TIMEOUT = """#!/usr/bin/env bash
shift
if [ "$1" = bash ]; then echo '220 mail.example.test Stalwart ESMTP'; exit 0; fi
exec "$@"
"""

STAND_IN_ENV = """MAIL_DOMAIN=example.test
MAIL_NAME=mail.example.test
WEBMAIL_NAME=webmail.example.test
"""


def _program(path, text):
    path.write_text(text)
    path.chmod(path.stat().st_mode | stat.S_IXUSR)


class StandInWatch:
    """A copy of deploy/watch.sh and status.sh in a finished install's folder, on stand-ins first on PATH."""

    def __init__(self, tmp_path):
        self.home = tmp_path
        self.folder = tmp_path / "deploy"
        self.folder.mkdir()
        for script in SCRIPTS:
            shutil.copy(DEPLOY / script, self.folder / script)
        (self.folder / ".env").write_text(STAND_IN_ENV)
        (self.folder / ".provisioned").touch()
        self.monitor(f"HC_WATCH_URL={CHECK}\n")
        self.stand_ins = tmp_path / "bin"
        self.stand_ins.mkdir()
        _program(self.stand_ins / "docker", STAND_IN_DOCKER)
        _program(self.stand_ins / "curl", STAND_IN_CURL)
        _program(self.stand_ins / "openssl", STAND_IN_OPENSSL)
        _program(self.stand_ins / "df", STAND_IN_DF)
        _program(self.stand_ins / "timeout", STAND_IN_TIMEOUT)
        # flock: the lock is another run's when FLOCK_HELD=1.
        _program(self.stand_ins / "flock", '#!/usr/bin/env bash\n[ "${FLOCK_HELD:-0}" != 1 ]\n')
        _program(self.stand_ins / "id", "#!/usr/bin/env bash\necho \"${UID_IS:-0}\"\n")

    def monitor(self, text):
        (self.folder / "monitor.env").write_text(text)

    def run(self, *args, script="watch.sh", **settings):
        environment = {
            "PATH": f"{self.stand_ins}{os.pathsep}{os.environ['PATH']}",
            "HOME": str(self.home),
            "HEALTHZ_BODY": HEALTHY,
            **{name: str(value) for name, value in settings.items()},
        }
        return subprocess.run(["bash", str(self.folder / script), *args], capture_output=True, text=True,
                              timeout=60, env=environment, stdin=subprocess.DEVNULL)

    def codes(self, *args, **settings):
        done = self.run(*args, **settings)
        assert done.returncode in (0, 2), done.stderr
        codes = done.stdout.split()
        assert (done.returncode == 2) == bool(codes), done
        return codes

    def pings(self):
        pings = self.home / "pings"
        return pings.read_text().splitlines() if pings.exists() else []


@pytest.fixture
def watch(tmp_path):
    if not shutil.which("bash"):
        pytest.skip("watch.sh needs bash")
    return StandInWatch(tmp_path)


def test_a_well_install_raises_no_code_and_pings_its_check(watch):
    assert watch.codes() == []
    assert watch.pings() == [f"{CHECK}|"]
    assert (watch.folder / ".watched").exists()


def test_mailmind_s_health_check_unanswered_is_mailmind_down_sent_to_fail(watch):
    assert watch.codes(HEALTHZ_STATUS="000", HEALTHZ_BODY="") == ["mailmind_down"]
    assert watch.pings() == [f"{CHECK}/fail|mailmind_down"]
    # A 503 while it opens its people's mail is down too, for as long as it lasts.
    assert watch.codes(HEALTHZ_STATUS="503", HEALTHZ_BODY='{"ok":false,"starting":true}') == ["mailmind_down"]


def test_the_health_check_s_failing_syncs_and_its_own_codes_are_passed_on(watch):
    body = healthz(ok=False, people_sync_failing=3, watch=["reconcile_refused", "not a code", "Not_A_Code"])
    assert watch.codes(HEALTHZ_BODY=body) == ["sync_failing=3", "reconcile_refused"]
    assert watch.pings() == [f"{CHECK}/fail|sync_failing=3 reconcile_refused"]
    # Without the spaces too.
    compact = json.dumps(json.loads(body), separators=(",", ":"))
    assert watch.codes(HEALTHZ_BODY=compact) == ["sync_failing=3", "reconcile_refused"]


def test_stalwart_stopped_is_stalwart_down(watch):
    assert watch.codes(STALWART_STOPPED=1) == ["stalwart_down"]


def test_a_certificate_ending_within_the_days_is_named_with_the_days_it_has_left(watch):
    left = 3 * 86400 + 3600
    assert watch.codes(CERT_LEFT=left) == ["cert_mail_3d", "cert_web_3d"]
    assert watch.codes(CERT_LEFT=0) == ["cert_mail_0d", "cert_web_0d"]
    # Within WATCH_CERT_DAYS only: at 0 days, one that hasn't ended is well.
    watch.monitor(f"HC_WATCH_URL={CHECK}\nWATCH_CERT_DAYS=0\n")
    assert watch.codes(CERT_LEFT=left) == []


def test_nothing_on_443_is_caddy_down(watch):
    assert watch.codes(CADDY_DOWN=1) == ["caddy_down"]


def test_a_disk_as_full_as_the_setting_is_disk_low(watch):
    assert watch.codes(DISK_USED=89) == []
    assert watch.codes(DISK_USED=90) == ["disk_low"]        # WATCH_DISK_PERCENT's default
    watch.monitor("WATCH_DISK_PERCENT=0\n")
    assert watch.codes() == ["disk_low"]


def test_panics_are_counted_since_the_watch_last_ran(watch):
    assert watch.codes(PANICS=2) == ["panics=2"]


def test_the_recovery_admin_left_behind_is_recovery_env_present(watch):
    assert watch.codes(RECOVERY_IN_ENV=1) == ["recovery_env_present"]
    (watch.folder / "stalwart-recovery.env").write_text("STALWART_RECOVERY_ADMIN=recovery:x\n")
    assert watch.codes() == ["recovery_env_present"]


def test_no_backup_for_26_hours_is_backup_stale_once_backups_are_set_up(watch):
    backup_env = watch.folder / "backup.env"
    backup_env.write_text("RESTIC_REPOSITORY=/var/tmp/repo\n")
    # Set up just now, the first backup still to come.
    assert watch.codes() == []
    long_ago = time.time() - 27 * 3600
    os.utime(backup_env, (long_ago, long_ago))
    assert watch.codes() == ["backup_stale"]
    done = watch.folder / ".backed-up"
    done.touch()
    assert watch.codes() == []
    os.utime(done, (long_ago, long_ago))
    assert watch.codes() == ["backup_stale"]


def test_no_ping_looks_and_reports_nowhere(watch):
    assert watch.codes("--no-ping", HEALTHZ_STATUS="000") == ["mailmind_down"]
    assert watch.pings() == []
    assert not (watch.folder / ".watched").exists()


def test_a_look_with_no_ping_never_waits_for_a_run_that_pings_nor_shuts_it_out(watch):
    # The timer's run holds the lock: status.sh still looks.
    assert watch.codes("--no-ping", FLOCK_HELD=1, HEALTHZ_STATUS="000") == ["mailmind_down"]
    said = watch.run(script="status.sh", FLOCK_HELD=1)
    assert said.returncode == 0, said.stderr
    assert said.stdout.startswith("All is well")
    # Two runs that ping stay apart.
    held = watch.run(FLOCK_HELD=1)
    assert held.returncode == 1
    assert "another watch is running" in held.stderr
    assert watch.pings() == []


def test_a_check_that_isn_t_an_https_url_is_never_pinged(watch):
    watch.monitor("HC_WATCH_URL=http://hc-ping.example.test/watch\n")
    assert watch.codes() == []
    assert watch.pings() == []


def test_it_runs_as_root_alone(watch):
    done = watch.run(UID_IS=1000)
    assert done.returncode == 1
    assert "root" in done.stderr


def test_status_says_each_code_in_words(watch):
    done = watch.run(script="status.sh", HEALTHZ_STATUS="000", PANICS=1)
    assert done.returncode == 2, done.stderr
    assert "MailMind's webmail doesn't answer its health check" in done.stdout
    assert "panicked 1 times" in done.stdout
    assert watch.pings() == []
    well = watch.run(script="status.sh")
    assert well.returncode == 0, well.stderr
    assert well.stdout.startswith("All is well")


# ── on the install ─────────────────────────────────────────────────────────────────────────────────────────────────

def _watched():
    """(exit code, codes) of one look at the install, as root, reported nowhere."""
    done = run("sudo", str(DEPLOY / "watch.sh"), "--no-ping", check=False, timeout=180)
    assert done.returncode in (0, 2), done.stdout + done.stderr
    return done.returncode, done.stdout.split()


@pytest.mark.install
@pytest.mark.timeout(900)
def test_the_install_s_watch_finds_nothing_and_then_mailmind_down(install):
    assert os.geteuid() != 0, "run as the runner's user: the scripts are asked of sudo, as our team would"
    # install.sh switched the timer on, and the service the timer starts runs.
    assert run("systemctl", "is-enabled", "mailmind-watch.timer", check=False).stdout.strip() == "enabled"
    started = run("sudo", "systemctl", "start", "mailmind-watch.service", check=False, timeout=300)
    journal = run("sudo", "journalctl", "-u", "mailmind-watch.service", "--no-pager", "--lines", "40", check=False)
    assert started.returncode == 0, journal.stdout

    until = time.monotonic() + SETTLES_WITHIN
    while True:
        code, codes = _watched()
        if not codes:
            break
        assert time.monotonic() < until, f"the install never settled: {codes}"
        time.sleep(10)
    assert code == 0

    install.compose("stop", "-t", "10", "mailmind")
    try:
        code, codes = _watched()
        assert code == 2
        assert "mailmind_down" in codes, codes
        said = run("sudo", str(DEPLOY / "status.sh"), check=False, timeout=180)
        assert said.returncode == 2
        assert "MailMind's webmail doesn't answer its health check" in said.stdout
    finally:
        install.compose("start", "mailmind")
    until = time.monotonic() + 120
    while "mailmind_down" in _watched()[1]:
        assert time.monotonic() < until, "MailMind didn't answer again"
        time.sleep(5)
