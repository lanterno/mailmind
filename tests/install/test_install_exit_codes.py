"""deploy/install.sh's exit codes, on stand-ins for docker and provision.sh: a step that fails ends the install with
1, whatever the step's own code was, so a seal's 3 (the item is sealed already) is never read as 3, "installed, no
certificate yet". Runs everywhere: nothing is installed, and only the stand-ins are run (conftest.py's
`stand_in_install`).
"""
import pytest


def test_the_stand_ins_install(stand_in_install):
    done = stand_in_install.run()
    assert done.returncode == 0, done.stderr
    assert "Installed." in done.stdout


def test_an_item_sealed_already_ends_with_1_not_3(stand_in_install):
    # A rerun after only Stalwart's volumes were removed: the seal finds the API key there and ends with 3.
    done = stand_in_install.run(SEAL_EXIT=3)
    assert done.returncode == 1, done.stderr
    assert "a step failed" in done.stderr
    assert not (stand_in_install.folder / ".provisioned").exists()


@pytest.mark.parametrize("code", [3, 4, 5, 7])
def test_provisioning_the_listeners_failing_ends_with_1(stand_in_install, code):
    done = stand_in_install.run(NETWORK_EXIT=code)
    assert done.returncode == 1, done.stderr
    assert f"ended with {code}" in done.stderr
