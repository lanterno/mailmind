"""The API suite: what the MailMind server answers over HTTP, over the fictional world, its clock frozen at conftest.NOW.

The server is a program the suite starts (support/served.py): the Rust server behind its test launcher. A test reaches
it over HTTP, as the page does, and through the fakes it talks to, and records what it answered in the golden files
under tests/golden/. The world, the fakes and the golden files are this process's; nothing a test asserts comes from
inside the server.

`app` is that program: its .clock moves the frozen time in both processes, .work(job, ...) runs one pass of a
background job (no worker runs on its own), .settle() waits for the work requests started, and .restart() stops it and
starts it again over what it stored. `world.deliver` puts a message on the fake server and has the server sync that
folder.

A test may read the database file (support/stored.py; its schema is the one tests/golden/schema_v*.sql pins), and change
it only while the server is stopped (`with app.stopped():`), as the world was made before the server started. It never
reaches into the server to make it do something: the server is another process.
"""
import pytest

import conftest
import served


@pytest.fixture(autouse=True)
def _keychain_shared_with_the_server(tmp_path_factory, monkeypatch):
    served.share_keychain(tmp_path_factory, monkeypatch)


@pytest.fixture
def app(request, world, tiny_build, tmp_path_factory):
    """The server, started over this test's world with its clock at NOW and serving the tiny build, stopped when the
    test ends."""
    with served.serving(request, world, tiny_build, tmp_path_factory, conftest.NOW, conftest._home) as server:
        yield server
