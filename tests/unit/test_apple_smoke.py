"""`just apple smoke`'s iPhone half (shells/apple/Measure/smoke.sh), on stand-ins for xcrun and codesign.

A run whose app never showed mail far down fails, says what simctl returned, and keeps what tells a crash, the system
ending the app and a hang apart: the simulator's log of the app since its launch and any crash report written after
it, never an older one. A run that passes keeps neither. Either way the simulator it booted is shut again. CI's
apple job prints what was kept when the check fails. And smoke.sh passes shellcheck.
"""
import os
import pathlib
import shutil
import stat
import subprocess

import pytest

SMOKE = pathlib.Path(__file__).resolve().parents[2] / "shells" / "apple" / "Measure" / "smoke.sh"

# xcrun simctl, each call written down in $HOME/calls: one fictional iPhone, not booted, and a launch that prints
# what the app would (scrolled_ms when APP is "passes", nothing else) and ends with STATUS. CRASH names a crash
# report the launch writes, as the system does when the app crashes.
STAND_IN_XCRUN = """#!/usr/bin/env bash
printf 'xcrun %s\\n' "$*" >> "$HOME/calls"
case "$*" in
  "simctl list devices available --json")
    echo '{"devices": {"com.apple.CoreSimulator.SimRuntime.iOS-26-1": [{"udid": "0000-PHONE", "name": "iPhone 17"}],
                       "com.apple.CoreSimulator.SimRuntime.watchOS-26-0": [{"udid": "0000-WATCH", "name": "Watch"}]}}' ;;
  "simctl list devices booted") ;;
  "simctl launch "*)
    if [[ -n "${CRASH:-}" ]]; then sleep 1; touch "$CRASH"; fi
    [[ "$APP" == passes ]] && echo "first_rows_ms=4000.0" && echo "scrolled_ms=55.0"
    echo "io.github.lanterno.mailmind: 4242"
    exit "${STATUS:-0}" ;;
  "simctl spawn 0000-PHONE log show "*) echo "MailMind: what the simulator logged of the app" ;;
esac
"""

STAND_IN_CODESIGN = """#!/usr/bin/env bash
printf 'codesign %s\\n' "$*" >> "$HOME/calls"
"""


def _executable(path, text):
    path.write_text(text)
    path.chmod(path.stat().st_mode | stat.S_IXUSR)


@pytest.fixture
def shell(tmp_path):
    """smoke.sh copied into a shells/apple of the test's own, so what it keeps lands in the temp directory."""
    here = tmp_path / "apple"
    (here / "Measure").mkdir(parents=True)
    shutil.copy(SMOKE, here / "Measure" / "smoke.sh")
    bin_ = tmp_path / "bin"
    bin_.mkdir()
    _executable(bin_ / "xcrun", STAND_IN_XCRUN)
    _executable(bin_ / "codesign", STAND_IN_CODESIGN)
    home = tmp_path / "home"
    (home / "Library" / "Logs" / "DiagnosticReports").mkdir(parents=True)
    return here, bin_, home


def _smoke(shell, **env):
    here, bin_, home = shell
    environment = {**os.environ, "PATH": f"{bin_}{os.pathsep}{os.environ['PATH']}", "HOME": str(home), **env}
    return subprocess.run(["bash", str(here / "Measure" / "smoke.sh"), "ios"], capture_output=True, text=True,
                          env=environment, timeout=60, check=False)


def test_a_silent_run_fails_and_keeps_the_simulators_log_and_the_crash_report(shell):
    here, _, home = shell
    reports = home / "Library" / "Logs" / "DiagnosticReports"
    older = reports / "MailMind-2026-01-01-000000.ips"
    older.write_text("a crash before this run")
    os.utime(older, (0, 0))
    crash = reports / "MailMind-2026-12-07-010203.ips"

    done = _smoke(shell, APP="silent", STATUS="139", CRASH=str(crash))

    assert done.returncode == 1, done.stdout + done.stderr
    assert "The iPhone app's list never showed mail far down." in done.stderr
    assert "simctl returned 139" in done.stderr
    kept = here / "build" / "smoke"
    assert (kept / "ios-system.log").read_text() == "MailMind: what the simulator logged of the app\n"
    assert (kept / crash.name).exists()
    assert not (kept / older.name).exists()
    calls = (home / "calls").read_text().splitlines()
    log_show = [call for call in calls if " log show " in call]
    assert log_show and 'process == "MailMind"' in log_show[0]
    # The log is read while the simulator still runs, then the simulator it booted is shut.
    assert calls.index(log_show[0]) < calls.index("xcrun simctl shutdown 0000-PHONE")


def test_a_run_out_of_time_says_what_simctl_returned(shell):
    done = _smoke(shell, APP="silent", STATUS="124")
    assert done.returncode == 1
    assert "simctl returned 124" in done.stderr


def test_a_run_that_shows_mail_far_down_passes_and_keeps_nothing_more(shell):
    here, _, home = shell
    done = _smoke(shell, APP="passes")

    assert done.returncode == 0, done.stdout + done.stderr
    assert "scrolled_ms=55.0" in (here / "build" / "smoke" / "ios.log").read_text()
    assert "iPhone 17 on iOS-26-1" in done.stdout
    assert not (here / "build" / "smoke" / "ios-system.log").exists()
    calls = (home / "calls").read_text().splitlines()
    assert not [call for call in calls if " log show " in call]
    assert "xcrun simctl shutdown 0000-PHONE" in calls


def test_a_run_drops_what_an_earlier_failure_kept(shell):
    here, _, _ = shell
    kept = here / "build" / "smoke"
    kept.mkdir(parents=True)
    (kept / "ios-system.log").write_text("an earlier run's")
    (kept / "MailMind-2026-12-06-000000.ips").write_text("an earlier run's")

    assert _smoke(shell, APP="passes").returncode == 0
    assert not (kept / "ios-system.log").exists()
    assert not (kept / "MailMind-2026-12-06-000000.ips").exists()


@pytest.mark.skipif(not shutil.which("shellcheck"), reason="shellcheck isn't installed")
def test_smoke_sh_passes_shellcheck():
    done = subprocess.run(["shellcheck", str(SMOKE)], capture_output=True, text=True, check=False, timeout=60)
    assert done.returncode == 0, done.stdout
