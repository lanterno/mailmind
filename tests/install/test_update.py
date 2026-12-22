"""deploy/install.sh run again over a finished install: the update, and its way back.

Everywhere, on stand-ins for docker, curl, backup.sh and backup-common.sh: the install is backed up with the version
that runs before anything is pulled, the new version's migrations are tried before it starts, and a version that never
answers its health check, or that can't open mail the version before opened, is rolled back to the one
deploy/.env.previous names; when that one doesn't come up either, or can't open mail it opened before the update (a
database the update's version migrated), what it says names the backup to restore. An update that came up behind a Caddy
that shows no certificate for the webmail says so, and keeps the new version. And install.sh and install-common.sh pass
shellcheck.

On a real install (conftest.py says where it runs: CI's install job, after the backup drill and the watch, so
backup.env names a folder on the runner): the built image, pushed to a registry of the test's own on loopback, is
updated to by its digest, which is the image the install runs already, and comes up; then an image whose server
listens on another port, so its health check never answers, is rolled back, and the install runs the one before again.
"""
import os
import pathlib
import re
import shutil
import subprocess
import time

import pytest

from stand_ins import caddy, program

DEPLOY = pathlib.Path(__file__).resolve().parents[2] / "deploy"

OLD = "ghcr.io/lanterno/mailmind-server@sha256:" + "a" * 64
NEW = "ghcr.io/lanterno/mailmind-server@sha256:" + "b" * 64
# The id restic gives the backup the update takes, which a failed rollback names for restore.sh.
SNAPSHOT = "c" * 64
# What the stand-in compose runs when .env names no image: the repo's build, by its generation.
BUILT = "mailmind-server:local#{}"
# How long an update on stand-ins may take. One rolled back past two versions that never answer asks each its health
# check HEALTH_TRIES times, about 240 programs started, which takes 2 s on an idle Mac and past a minute on one running
# the whole suite with browsers beside it.
RUN_TIMEOUT = 240


def run(*args, check=True, timeout=60, **kwargs):
    """A program's run, its output as text."""
    return subprocess.run(args, capture_output=True, text=True, check=check, timeout=timeout, **kwargs)


@pytest.mark.skipif(not shutil.which("shellcheck"), reason="shellcheck isn't installed")
@pytest.mark.parametrize("script", ["install.sh", "install-common.sh"])
def test_install_sh_passes_shellcheck(script):
    done = run("shellcheck", "-x", script, cwd=DEPLOY, check=False)
    assert done.returncode == 0, done.stdout


# ── install.sh's update on stand-ins, which runs everywhere ──────────────────────────────────────────────────────

# docker, each call written down in $HOME/calls. MailMind's container is $HOME/container, running $HOME/running: `up`
# starts .env's image (the repo's build, by its generation in $HOME/build, when .env names none) in a new container
# if it isn't the one running. check-upgrade ends with CHECK_EXIT.
STAND_IN_DOCKER = """#!/usr/bin/env bash
printf 'docker %s\\n' "$*" >> "$HOME/calls"
generation() { cat "$HOME/build" 2> /dev/null || echo 0; }
case "$*" in
  "compose ps -aq mailmind") cat "$HOME/container" 2> /dev/null ;;
  "inspect -f {{.Image}} "*) echo sha256:0123456789abcdef ;;
  "compose build mailmind") echo $(( $(generation) + 1 )) > "$HOME/build" ;;
  "tag mailmind-server:before-update mailmind-server:local") echo 0 > "$HOME/build" ;;
  *" db check-upgrade --all-people") exit "${CHECK_EXIT:-0}" ;;
  "compose logs "*) echo 'ERROR [serve] the server stopped: it could not listen' ;;
  "compose up -d")
    image=$(sed -n 's/^MAILMIND_IMAGE=//p' .env | tail -1)
    [ -n "$image" ] || image="mailmind-server:local#$(generation)"
    if [ "$image" != "$(cat "$HOME/running")" ]; then
      printf '%s' "$image" > "$HOME/running"
      echo "c$RANDOM$RANDOM" > "$HOME/container"
    fi ;;
esac
exit 0
"""

# curl: MailMind's health check answers 200, but 000 while the image running is one of BROKEN's. Its people_unopened
# is BEFORE_UNOPENED in the container that ran before the update (c0), and once started again as UNOPENED says for
# the image running ("<image>=<count> ...", 0 for one it doesn't name).
STAND_IN_CURL = """#!/usr/bin/env bash
running=$(cat "$HOME/running")
case " ${BROKEN:-} " in
  *" $running "*) printf 000; exit 7 ;;
esac
unopened=${BEFORE_UNOPENED:-0}
if [ "$(cat "$HOME/container")" != c0 ]; then
  unopened=0
  for each in ${UNOPENED:-}; do
    [ "${each%=*}" != "$running" ] || unopened=${each##*=}
  done
fi
printf '{"ok":true,"people_open":3,"people_unopened":%s,"sessions":0,"watch":[]}\\n200' "$unopened"
"""

# backup.sh: written down with the image it was handed, and ending with BACKUP_EXIT.
STAND_IN_BACKUP = """#!/usr/bin/env bash
printf 'backup.sh MAILMIND_IMAGE=%s\\n' "${MAILMIND_IMAGE:-}" >> "$HOME/calls"
date -u +%Y-%m-%dT%H:%M:%SZ > .backed-up
exit "${BACKUP_EXIT:-0}"
"""

# backup-common.sh: restic's latest snapshot is SNAPSHOT (beside a tree id, which is no snapshot's), and the timer is
# switched on in words alone.
STAND_IN_BACKUP_COMMON = """# shellcheck shell=bash
BACKUP_HOST=mailmind
backup_run_folder() { mktemp -d "$HOME/run.XXXXXX"; }
backup_password() { : > "$1"; }
backup_restic() {
  shift 2
  printf 'restic %s\\n' "$*" >> "$HOME/calls"
  [ "$1" != snapshots ] || printf '[{"time":"2026-12-06T03:15:00Z","tree":"%s","paths":["/volumes"],"id":"%s","short_id":"%s"}]\\n' \\
    "$(printf 'd%.0s' {1..64})" "${SNAPSHOT:-}" "${SNAPSHOT:0:8}"
}
backup_timer_on() { echo 'backup timer on' >> "$HOME/calls"; }
"""

STAND_IN_ENV = """MAIL_DOMAIN=example.test
MAIL_NAME=mail.example.test
WEBMAIL_NAME=webmail.example.test
ACME_EMAIL=ops@example.test
STALWART_ACME=off
MAILMIND_MAIL_HOST=127.0.0.1
MAILMIND_MAIL_IMAP_PORT=993
MAILMIND_MAIL_SMTP_PORT=465
"""


def _image(text):
    """MAILMIND_IMAGE as the .env `text` sets it (the last line that does), or None."""
    found = re.findall(r"^MAILMIND_IMAGE=(.*)$", text, re.M)
    return found[-1] if found else None


class StandInUpdate:
    """A copy of deploy/install.sh in a finished install's folder, running `running`, with .env naming `image` and
    .env.previous `previous` (None: no MAILMIND_IMAGE line)."""

    def __init__(self, tmp_path, image=NEW, previous=OLD, running=OLD):
        self.home = tmp_path
        self.folder = tmp_path / "deploy"
        self.folder.mkdir()
        shutil.copy(DEPLOY / "install.sh", self.folder / "install.sh")
        shutil.copy(DEPLOY / "install-common.sh", self.folder / "install-common.sh")
        program(self.folder / "backup.sh", STAND_IN_BACKUP)
        (self.folder / "backup-common.sh").write_text(STAND_IN_BACKUP_COMMON)
        (self.folder / "backup.env").write_text("RESTIC_REPOSITORY=/var/tmp/repo\n")
        (self.folder / "install-key").write_text("0" * 64 + "\n")
        (self.folder / ".provisioned").touch()
        self.env = self.folder / ".env"
        self.previous = self.folder / ".env.previous"
        self.env.write_text(STAND_IN_ENV + (f"MAILMIND_IMAGE={image}\n" if image else ""))
        self.previous.write_text(STAND_IN_ENV + (f"MAILMIND_IMAGE={previous}\n" if previous else ""))
        (tmp_path / "running").write_text(running)
        (tmp_path / "container").write_text("c0\n")
        self.stand_ins = tmp_path / "bin"
        self.stand_ins.mkdir()
        program(self.stand_ins / "docker", STAND_IN_DOCKER)
        program(self.stand_ins / "curl", STAND_IN_CURL)
        caddy(self.stand_ins)
        program(self.stand_ins / "id", "#!/usr/bin/env bash\necho 0\n")
        program(self.stand_ins / "sleep", "#!/usr/bin/env bash\nexit 0\n")

    def run(self, **settings):
        environment = {
            "PATH": f"{self.stand_ins}{os.pathsep}{os.environ['PATH']}",
            "HOME": str(self.home),
            "TMPDIR": str(self.home),
            "INSTALL_NONINTERACTIVE": "1",
            "SNAPSHOT": SNAPSHOT,
            **{name: str(value) for name, value in settings.items()},
        }
        return subprocess.run(["bash", str(self.folder / "install.sh")], capture_output=True, text=True,
                              timeout=RUN_TIMEOUT, env=environment, stdin=subprocess.DEVNULL)

    def calls(self):
        calls = self.home / "calls"
        return calls.read_text().splitlines() if calls.exists() else []

    def called(self, prefix):
        """The index of the first call that starts with `prefix`, or None."""
        return next((i for i, call in enumerate(self.calls()) if call.startswith(prefix)), None)

    def ups(self):
        return self.calls().count("docker compose up -d")

    @property
    def running(self):
        return (self.home / "running").read_text()


@pytest.fixture
def update(tmp_path):
    if not shutil.which("bash"):
        pytest.skip("install.sh needs bash")
    return StandInUpdate(tmp_path)


def test_an_update_backs_up_with_the_version_that_runs_then_pulls_checks_and_starts(update):
    done = update.run()
    assert done.returncode == 0, done.stderr
    order = [update.called(step) for step in ("backup.sh MAILMIND_IMAGE=mailmind-server:before-update",
                                              "restic snapshots", "docker compose pull",
                                              "docker compose run --rm --no-deps -T mailmind db check-upgrade",
                                              "docker compose up -d")]
    assert None not in order and order == sorted(order), update.calls()
    assert update.called("docker tag sha256:0123456789abcdef mailmind-server:before-update") is not None
    assert update.running == NEW
    # The version that came up is the one the next update goes back to.
    assert _image(update.previous.read_text()) == NEW
    assert "Updated" in done.stdout
    assert "everyone signs in to the webmail again" in done.stdout
    assert "docker image rm mailmind-server:before-update" in update.calls()
    assert "backup timer on" in update.calls()


def test_an_update_to_the_image_that_runs_restarts_nothing(tmp_path):
    update = StandInUpdate(tmp_path, image=OLD)
    done = update.run()
    assert done.returncode == 0, done.stderr
    assert "Updated" in done.stdout
    assert "signs in" not in done.stdout


def test_an_update_behind_a_caddy_that_shows_no_certificate_says_so_and_keeps_the_new_version(update):
    done = update.run(CADDY_DOWN=1)
    assert done.returncode == 3, done.stderr
    assert "Caddy shows no certificate for webmail.example.test on 443" in done.stdout
    assert "docker compose logs caddy" in done.stdout
    # The version before would stand behind the same Caddy.
    assert update.running == NEW
    assert update.ups() == 1
    assert _image(update.previous.read_text()) == NEW


def test_an_image_named_by_its_tag_alone_is_refused_before_anything_is_done(tmp_path):
    update = StandInUpdate(tmp_path, image="ghcr.io/lanterno/mailmind-server:v1.2.3")
    done = update.run()
    assert done.returncode == 1
    assert "names no digest" in done.stderr
    assert update.called("backup.sh") is None
    assert update.called("docker compose pull") is None


def test_with_no_backup_set_up_an_update_is_refused(update):
    (update.folder / "backup.env").unlink()
    done = update.run()
    assert done.returncode == 1
    assert "backup.env isn't here" in done.stderr
    assert update.called("docker compose pull") is None


def test_a_backup_that_fails_stops_the_update_before_the_new_version_is_pulled(update):
    done = update.run(BACKUP_EXIT=1)
    assert done.returncode == 1
    assert "the backup before the update failed" in done.stderr
    assert update.called("docker compose pull") is None
    assert update.ups() == 0
    assert update.running == OLD


def test_migrations_that_fail_their_check_stop_the_update_with_the_version_before_named_again(update):
    done = update.run(CHECK_EXIT=1)
    assert done.returncode == 1
    assert "db\ncheck-upgrade said 1" in done.stderr
    assert update.ups() == 0
    assert update.running == OLD
    assert _image(update.env.read_text()) == OLD
    assert _image(update.previous.read_text()) == OLD


def test_no_one_s_database_yet_is_nothing_for_the_check_to_stop(update):
    done = update.run(CHECK_EXIT=2)
    assert done.returncode == 0, done.stderr
    assert update.running == NEW


def test_a_version_that_never_answers_its_health_check_is_rolled_back(update):
    done = update.run(BROKEN=NEW)
    assert done.returncode == 4, done.stderr
    assert "the version before runs again" in done.stderr
    # Why it didn't come up, from its own log, before it is replaced.
    assert "the server stopped: it could not listen" in done.stderr
    assert "Everyone signs in to the webmail again" in done.stderr
    assert update.ups() == 2
    assert update.running == OLD
    assert _image(update.env.read_text()) == OLD
    # The rest of .env is as it was.
    assert update.env.read_text() == STAND_IN_ENV + f"MAILMIND_IMAGE={OLD}\n"
    assert _image(update.previous.read_text()) == OLD
    # The image that ran is kept under its own name until an update comes up.
    assert "docker image rm mailmind-server:before-update" not in update.calls()


def test_when_the_version_before_doesn_t_come_up_either_it_names_the_update_s_backup_to_restore(update):
    done = update.run(BROKEN=f"{NEW} {OLD}")
    assert done.returncode == 1
    assert "the version before didn't answer its health check either" in done.stderr
    assert "docker volume rm mailmind_stalwart-etc mailmind_stalwart-data mailmind_mailmind-data" in done.stderr
    assert f"sudo ./restore.sh {SNAPSHOT}\n" in done.stderr
    assert update.ups() == 2


def test_a_version_that_can_t_open_mail_the_version_before_opened_is_rolled_back(update):
    done = update.run(UNOPENED=f"{NEW}=2")
    assert done.returncode == 4, done.stderr
    assert "couldn't open 2 more people's mail than the version before" in done.stderr
    assert "the version before runs again" in done.stderr
    assert update.running == OLD
    assert _image(update.env.read_text()) == OLD
    assert "docker image rm mailmind-server:before-update" not in update.calls()


def test_when_the_version_before_can_t_open_mail_it_opened_before_it_names_the_update_s_backup_to_restore(update):
    # The update's version never answered, after migrating some people's databases, which the version before can't open.
    done = update.run(BROKEN=NEW, UNOPENED=f"{OLD}=3")
    assert done.returncode == 1, done.stderr
    assert "the version before came up, but couldn't open 3 more people's mail than it did\nbefore the update" in done.stderr
    assert "docker volume rm mailmind_stalwart-etc mailmind_stalwart-data mailmind_mailmind-data" in done.stderr
    assert f"sudo ./restore.sh {SNAPSHOT}\n" in done.stderr
    assert "the version before runs again" not in done.stderr
    assert update.running == OLD


def test_people_whose_mail_couldn_t_be_opened_before_the_update_don_t_stop_it(update):
    done = update.run(BEFORE_UNOPENED=1, UNOPENED=f"{NEW}=1")
    assert done.returncode == 0, done.stderr
    assert update.running == NEW
    assert _image(update.previous.read_text()) == NEW


def test_a_backup_whose_id_can_t_be_read_is_named_by_its_time(update):
    done = update.run(BROKEN=f"{NEW} {OLD}", SNAPSHOT="")
    assert done.returncode == 1
    backed_up = (update.folder / ".backed-up").read_text().strip()
    assert f"sudo ./restore.sh <the id of the backup taken at {backed_up}" in done.stderr


def test_with_no_record_of_the_version_before_nothing_is_put_back(update):
    update.previous.unlink()
    done = update.run(BROKEN=NEW)
    assert done.returncode == 1
    assert "no record of the version before" in done.stderr
    assert f"sudo ./restore.sh {SNAPSHOT}" in done.stderr
    assert update.ups() == 1
    assert _image(update.env.read_text()) == NEW


def test_a_build_of_the_repo_that_never_answers_is_undone_from_the_image_that_ran(tmp_path):
    update = StandInUpdate(tmp_path, image=None, previous=None, running=BUILT.format(0))
    done = update.run(BROKEN=BUILT.format(1))
    assert done.returncode == 4, done.stderr
    assert update.called("docker compose build mailmind") is not None
    assert "docker tag mailmind-server:before-update mailmind-server:local" in update.calls()
    assert update.running == BUILT.format(0)
    assert _image(update.env.read_text()) is None


def test_an_update_from_the_repo_s_build_to_an_image_that_fails_goes_back_to_the_build(tmp_path):
    update = StandInUpdate(tmp_path, image=NEW, previous=None, running=BUILT.format(0))
    done = update.run(BROKEN=NEW)
    assert done.returncode == 4, done.stderr
    assert update.running == BUILT.format(0)
    assert _image(update.env.read_text()) is None


# ── on the install ─────────────────────────────────────────────────────────────────────────────────────────────────

# A registry of the test's own, on loopback, to take the built image by its digest as an install takes a release's.
REGISTRY_IMAGE = "registry:3.1.3@sha256:29172d09b5bc18e830ee72cb587f969766f6305b479daacab52575e1bbc27469"
REGISTRY = "127.0.0.1:15000"
REGISTRY_NAME = "mailmind-update-registry"


def _sudo_read(path):
    return run("sudo", "cat", str(path)).stdout


def _set_image(image):
    """MAILMIND_IMAGE in the install's .env set to `image` (None: taken out), the rest of it as it was."""
    kept = [line for line in _sudo_read(DEPLOY / ".env").splitlines() if not line.startswith("MAILMIND_IMAGE=")]
    text = "".join(f"{line}\n" for line in kept + ([f"MAILMIND_IMAGE={image}"] if image else []))
    run("sudo", "tee", str(DEPLOY / ".env"), input=text)


def _pushed(tag):
    """`tag` pushed to the registry, by the digest the registry gave it."""
    pushed = run("docker", "push", f"{REGISTRY}/{tag}", timeout=600).stdout
    digest = re.search(r"digest: (sha256:[0-9a-f]{64})", pushed).group(1)
    return f"{REGISTRY}/{tag.split(':')[0]}@{digest}"


def _running(install):
    """The image MailMind's container was started from, as compose named it."""
    container = install.compose("ps", "-q", "mailmind").stdout.strip()
    return run("docker", "inspect", "-f", "{{.Config.Image}}", container).stdout.strip()


def _healthy():
    done = run("curl", "-s", "-m", "5", "-o", "/dev/null", "-w", "%{http_code}", "http://127.0.0.1:8721/healthz",
               check=False)
    return done.stdout == "200"


def _install_again():
    return run("sudo", "INSTALL_NONINTERACTIVE=1", str(DEPLOY / "install.sh"), check=False, timeout=600)


@pytest.fixture
def images(install):
    """(the built image, one that never answers its health check), each in the registry by its digest; the registry
    and the install's .env as they were afterwards."""
    env = _sudo_read(DEPLOY / ".env")
    run("docker", "run", "-d", "--rm", "--name", REGISTRY_NAME, "-p", f"{REGISTRY}:5000", REGISTRY_IMAGE, timeout=300)
    try:
        until = time.monotonic() + 60
        while run("curl", "-s", "-o", "/dev/null", "-w", "%{http_code}", f"http://{REGISTRY}/v2/",
                  check=False).stdout != "200":
            assert time.monotonic() < until, "the registry never answered"
            time.sleep(1)
        run("docker", "tag", "mailmind-server:local", f"{REGISTRY}/mailmind-server:update")
        built = _pushed("mailmind-server:update")
        # Its server listens on 8722, so 8721's health check never answers; its db commands work as the built one's.
        run("docker", "build", "-t", f"{REGISTRY}/mailmind-server:silent", "-",
            input='FROM mailmind-server:local\nCMD ["8722"]\n', timeout=300)
        silent = _pushed("mailmind-server:silent")
        yield built, silent
    finally:
        run("docker", "rm", "-f", REGISTRY_NAME, check=False)
        run("sudo", "tee", str(DEPLOY / ".env"), input=env)


@pytest.mark.install
@pytest.mark.timeout(1440)      # beyond the suite's 300 s: two updates, each with a backup, and two-minute waits
def test_the_install_updates_to_its_own_image_and_rolls_back_one_that_never_answers(install, images):
    assert os.geteuid() != 0, "run as the runner's user: install.sh is asked of sudo, as our team would"
    built, silent = images

    # The built image by its digest: the image the install runs already, now taken as a release's.
    _set_image(built)
    done = _install_again()
    assert done.returncode == 0, done.stdout + done.stderr
    assert "Updated" in done.stdout
    assert _running(install) == built
    assert _image(_sudo_read(DEPLOY / ".env.previous")) == built
    assert _healthy()

    # One whose health check never answers: rolled back to the built one, and .env names it again.
    _set_image(silent)
    done = _install_again()
    assert done.returncode == 4, done.stdout + done.stderr
    assert "the version before runs again" in done.stderr
    assert _running(install) == built
    assert _image(_sudo_read(DEPLOY / ".env")) == built
    assert _image(_sudo_read(DEPLOY / ".env.previous")) == built
    assert _healthy()
