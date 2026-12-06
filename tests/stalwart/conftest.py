"""The tests against a real Stalwart, which `just test-stalwart` starts in Docker and provisions as an install does
(deploy/stalwart/provision.sh), then names in MAILMIND_STALWART_* (support/stalwart.py). They are marked `stalwart`,
which a run leaves out unless it asks with `-m stalwart`, and they skip when no harness named a Stalwart.
"""
import pytest

from stalwart import Stalwart


@pytest.fixture(scope="session")
def stalwart():
    found = Stalwart.from_env()
    if found is None:
        pytest.skip("no Stalwart to test against: `just test-stalwart` starts one")
    return found
