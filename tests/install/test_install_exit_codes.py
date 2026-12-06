"""deploy/install.sh's exit codes, on stand-ins for docker and provision.sh: a step that fails ends the install with
1, whatever the step's own code was, so a seal's 3 (the item is sealed already) is never read as 3, "installed, no
certificate yet". Runs everywhere: nothing is installed, and only the stand-ins are run.
"""
import os
import pathlib
import shutil
import stat
import subprocess

import pytest

DEPLOY = pathlib.Path(__file__).resolve().parents[2] / "deploy"

# docker: every call answers 0 but those a test names, and reads what it is handed. No volume is there (a first
# install), and the seal ends with SEAL_EXIT.
DOCKER = """#!/usr/bin/env bash
case "$*" in
  "volume inspect"*) exit 1 ;;
  "ps "*) exit 0 ;;
  *" seal stalwart-api-key"*) cat > /dev/null; exit "${SEAL_EXIT:-0}" ;;
  *" seal "*|*"cat > /etc/stalwart/config.json"*) cat > /dev/null; exit 0 ;;
esac
exit 0
"""

# provision.sh: the config, an API key on descriptor 3, and the listeners ending with NETWORK_EXIT.
PROVISION = """#!/usr/bin/env bash
case "$1" in
  config-json) echo '{}' ;;
  identity) echo 'an-api-key' >&3 ;;
  network) exit "${NETWORK_EXIT:-0}" ;;
esac
"""

ENV = """MAIL_DOMAIN=example.test
MAIL_NAME=mail.example.test
WEBMAIL_NAME=webmail.example.test
ACME_EMAIL=ops@example.test
STALWART_ACME=off
MAILMIND_IMAGE=mailmind:test
"""


def _program(path, text):
    path.write_text(text)
    path.chmod(path.stat().st_mode | stat.S_IXUSR)


@pytest.fixture
def deploy(tmp_path):
    """A copy of deploy/install.sh beside a stand-in provision.sh and a .env, and stand-ins on PATH for docker, curl,
    id (root) and chown."""
    if not shutil.which("bash") or not shutil.which("openssl"):
        pytest.skip("install.sh needs bash and openssl")
    folder = tmp_path / "deploy"
    (folder / "stalwart").mkdir(parents=True)
    shutil.copy(DEPLOY / "install.sh", folder / "install.sh")
    _program(folder / "stalwart" / "provision.sh", PROVISION)
    (folder / ".env").write_text(ENV)
    stand_ins = tmp_path / "bin"
    stand_ins.mkdir()
    _program(stand_ins / "docker", DOCKER)
    _program(stand_ins / "curl", "#!/usr/bin/env bash\nprintf 200\n")
    _program(stand_ins / "id", "#!/usr/bin/env bash\necho 0\n")
    _program(stand_ins / "chown", "#!/usr/bin/env bash\nexit 0\n")
    return folder, stand_ins


def _install(deploy, tmp_path, **codes):
    folder, stand_ins = deploy
    environment = {
        "PATH": f"{stand_ins}{os.pathsep}{os.environ['PATH']}",
        "HOME": str(tmp_path),
        "TMPDIR": str(tmp_path),
        "INSTALL_NONINTERACTIVE": "1",
        **{name: str(code) for name, code in codes.items()},
    }
    return subprocess.run(["bash", str(folder / "install.sh")], capture_output=True, text=True, timeout=60,
                          env=environment, stdin=subprocess.DEVNULL)


def test_the_stand_ins_install(deploy, tmp_path):
    done = _install(deploy, tmp_path)
    assert done.returncode == 0, done.stderr
    assert "Installed." in done.stdout


def test_an_item_sealed_already_ends_with_1_not_3(deploy, tmp_path):
    # A rerun after only Stalwart's volumes were removed: the seal finds the API key there and ends with 3.
    done = _install(deploy, tmp_path, SEAL_EXIT=3)
    assert done.returncode == 1, done.stderr
    assert "a step failed" in done.stderr
    assert not (deploy[0] / ".provisioned").exists()


@pytest.mark.parametrize("code", [3, 4, 5, 7])
def test_provisioning_the_listeners_failing_ends_with_1(deploy, tmp_path, code):
    done = _install(deploy, tmp_path, NETWORK_EXIT=code)
    assert done.returncode == 1, done.stderr
    assert f"ended with {code}" in done.stderr
