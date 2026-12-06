"""deploy/measure.sh, the pilot's sampler, on a stand-in for docker: a minute MailMind's server isn't running (it crashed
and compose is starting it again) is a line with its fields empty, and sampling goes on. It reads /proc, so it runs on
Linux alone (CI's runners); `id` is a stand-in too, so it runs as no one in particular.
"""
import os
import pathlib
import signal
import subprocess
import sys
import time

import pytest

MEASURE = pathlib.Path(__file__).resolve().parents[2] / "deploy" / "measure.sh"

pytestmark = pytest.mark.skipif(not sys.platform.startswith("linux"), reason="measure.sh reads /proc: Linux only")

# Docker as measure.sh asks it: the service's container while `running` is there, its process's pid, and the data volume.
STAND_IN_DOCKER = """#!/usr/bin/env bash
case "$1 $2" in
  "ps -q") [[ "$*" == *service=mailmind* ]] && [ -e "$STATE/running" ] && echo c0ffee; exit 0 ;;
  "inspect --format") cat "$STATE/pid" ;;
  "volume inspect") cat "$STATE/data" ;;
  *) exit 2 ;;
esac
"""
NAMED_SERVER = """
import time
with open("/proc/self/comm", "w") as comm:
    comm.write("mailmind-server")
print("ready", flush=True)
time.sleep(600)
"""


def _program(path, text):
    path.write_text(text)
    path.chmod(0o755)


def _lines(csv):
    return csv.read_text().splitlines()[1:] if csv.exists() else []


def _until(what, timeout=20):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if what():
            return
        time.sleep(0.1)
    raise AssertionError("not in time")


@pytest.fixture
def stand_in(tmp_path):
    state = tmp_path / "state"
    (state / "people" / "ada").mkdir(parents=True)
    (state / "data").write_text(str(state))
    bin_ = tmp_path / "bin"
    bin_.mkdir()
    _program(bin_ / "docker", STAND_IN_DOCKER)
    _program(bin_ / "id", "#!/usr/bin/env bash\necho 0\n")
    # A process named as MailMind's server is: Python, naming itself through /proc, then saying so. Not a copy of sleep
    # under that name: where coreutils is one program that runs as what it is called (uutils', Ubuntu 26.04's), that copy
    # ends at once and stays a zombie with the name and no memory, and measure.sh reads it as a server that is up.
    process = subprocess.Popen([sys.executable, "-c", NAMED_SERVER], stdout=subprocess.PIPE, text=True)
    assert process.stdout.readline() == "ready\n", "the stand-in for MailMind's server didn't start"
    (state / "pid").write_text(str(process.pid))
    env = dict(os.environ, PATH=f"{bin_}:{os.environ['PATH']}", STATE=str(state), MEASURE_EVERY="1")
    yield state, env
    process.kill()
    process.wait()
    process.stdout.close()


def test_a_minute_the_server_is_down_is_a_line_with_its_fields_empty_and_sampling_goes_on(stand_in, tmp_path):
    state, env = stand_in
    csv = tmp_path / "measure.csv"
    (state / "running").touch()
    sampler = subprocess.Popen(["bash", str(MEASURE), str(csv)], env=env, stderr=subprocess.PIPE, text=True)
    try:
        _until(lambda: len(_lines(csv)) >= 1)
        (state / "running").unlink()
        _until(lambda: any(line.split(",")[1:3] == ["", ""] for line in _lines(csv)))
        (state / "running").touch()
        down = len(_lines(csv))
        _until(lambda: len(_lines(csv)) > down and _lines(csv)[-1].split(",")[1] != "")
        assert sampler.poll() is None, sampler.stderr.read()
    finally:
        sampler.send_signal(signal.SIGTERM)
        assert sampler.wait(timeout=10) == 0
    gap = next(line for line in _lines(csv) if line.split(",")[1] == "")
    assert gap.split(",")[1:4] == ["", "", "1"]
    assert gap.endswith(',""')


def test_the_people_column_is_those_with_data_not_those_signed_in(stand_in, tmp_path):
    # Everyone with a folder in people/ counts, signed in now or not: the column says so by its name, so nobody divides
    # memory by it as by budgets.toml's signed-in people.
    state, env = stand_in
    (state / "people" / "grace").mkdir()
    (state / "running").touch()
    csv = tmp_path / "measure.csv"
    done = subprocess.run(["bash", str(MEASURE), "--once", str(csv)], env=env, capture_output=True, text=True, timeout=30)
    assert done.returncode == 0, done.stderr
    header, line = csv.read_text().splitlines()
    assert header.split(",")[3] == "people_with_data"
    assert line.split(",")[3] == "2"


def test_the_server_not_running_when_sampling_starts_ends_it_with_1(stand_in, tmp_path):
    _, env = stand_in
    done = subprocess.run(["bash", str(MEASURE), "--once", str(tmp_path / "measure.csv")], env=env,
                          capture_output=True, text=True, timeout=30)
    assert done.returncode == 1
    assert "MailMind's server isn't running" in done.stderr
