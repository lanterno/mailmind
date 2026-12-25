"""Shared setup for the pytest-native tests in this directory.

Nothing here, or in any test, imports the server: it is a program the suites start (support/served.py, the Rust server
behind its test launcher) and reach over HTTP. Before any test runs, this takes every MAILMIND_* variable a developer
exported out of the environment, and any Claude key, sets the database key every test and every program it starts
encrypts with (MAILMIND_DB_KEY, never the Keychain's), and installs the tripwire in support/guard.py, which makes the
stand-in for the login Keychain. The two modes the suite passes under either way stay (MAILMIND_POOL and
MAILMIND_WARM_FOLDERS), so every test starts in the full profile and one that wants another sets it. With
MAILMIND_HOME gone, a test that forgets data_dir lands nowhere, and the tripwire guards the directory it named as it
guards the repo root. Every test then fails if the tripwire refused anything during it. The API itself is a local fake
(fakes/anthropic_api.py) for the whole session; it refuses every call that lacks its key, and the `ai` fixture supplies
that key. Without it there is no key, so AI is off and nothing reaches the fake.

`data_dir` makes a fresh temp directory holding a new database, which support/stored.py reads and writes directly.
Tests that touch the database, config, rules, views or audit trails must use it.
"""
import os
import time
from datetime import datetime, timezone

import pytest

import canaries
import guard
import stored

_home = os.environ.get("MAILMIND_HOME", "")
# What a developer exported reaches no test, so each starts from the defaults: every variable of MailMind's, the ones the
# harness hands a server it starts (MAILMIND_TEST_*, which a fixture sets for its test) among them, and the AI provider's.
# The modes the whole suite is meant to pass under either way and the harness's own names are the exception
# (guard.scrubbed says which).
for _variable in [name for name in os.environ if guard.scrubbed(name)]:
    os.environ.pop(_variable, None)
os.environ["TZ"] = "UTC"            # "today" and local times must not depend on the machine
# The database key, for this process and every program a test starts: no test reaches the Keychain (the tripwire
# refuses its program), and each database a test makes is encrypted with this.
os.environ["MAILMIND_DB_KEY"] = TEST_DB_KEY = stored.TEST_KEY
time.tzset()
if _home:
    guard.protect(_home)
guard.install()

# The frozen "now" for golden tests: a Monday noon, a day before the corpus's Outlook invite.
NOW = datetime(2026, 11, 2, 12, 0, tzinfo=timezone.utc)

# The end-to-end framework (tests/framework/mmtest): its options, markers and reports. It acts on tests/scenarios alone.
pytest_plugins = ["mmtest.plugin"]


def pytest_addoption(parser):
    parser.addoption("--update-golden", action="store_true",
                     help="rewrite tests/golden/ from what the app answers now, instead of comparing")
    parser.addoption("--browser", action="store_true",
                     help="also run the tests marked browser, which drive the page in Chromium")


# The tests each run only when asked for: marker -> (option, how to ask).
_OPT_IN = {"browser": ("--browser", "just test-full"), "scenario": ("--e2e", "just e2e")}


def pytest_collection_modifyitems(config, items):
    # The tests against a real Stalwart, against an install, and the measurements are left out of every run that doesn't
    # ask for them by marker (`-m stalwart`, as `just test-stalwart` does, `-m install` or `-m perf`), rather than listed
    # as skipped in each.
    for marker in ("stalwart", "install", "perf"):
        if marker in (config.option.markexpr or ""):
            continue
        left_out = [item for item in items if item.get_closest_marker(marker)]
        if left_out:
            config.hook.pytest_deselected(items=left_out)
            items[:] = [item for item in items if not item.get_closest_marker(marker)]
    for marker, (option, recipe) in _OPT_IN.items():
        if config.getoption(option):
            continue
        skip = pytest.mark.skip(reason=f"{marker} test: run with {option} ({recipe})")
        for item in items:
            if item.get_closest_marker(marker):
                item.add_marker(skip)


@pytest.hookimpl(wrapper=True)
def pytest_runtest_makereport(item, call):
    rep = yield
    if rep.when == "call":
        item.stash[_CALL_PASSED] = rep.passed
    return rep


_CALL_PASSED = pytest.StashKey[bool]()


@pytest.fixture(scope="session", autouse=True)
def anthropic_api():
    """The fake Claude API, there for every test run from this session
    (they inherit ANTHROPIC_BASE_URL). Without the `ai` fixture there is no key, so AI is off and
    nothing reaches it."""
    from fakes.anthropic_api import FakeAnthropic
    with FakeAnthropic() as fake:
        os.environ["ANTHROPIC_BASE_URL"] = fake.url
        try:
            yield fake
        finally:
            os.environ.pop("ANTHROPIC_BASE_URL", None)


@pytest.fixture(autouse=True)
def _anthropic_reset(anthropic_api):
    """The fake Claude API as the test begins: nothing asked, nothing queued. It is the first of the AI providers whose
    requests a world's canaries are looked for in (support/canaries.py); a fixture that makes another lists it there."""
    anthropic_api.reset()
    canaries.PROVIDERS.clear()
    canaries.provider("the fake Claude API", anthropic_api, anthropic_api.KEY)
    yield
    canaries.PROVIDERS.clear()


@pytest.fixture(autouse=True)
def _no_nameserver(monkeypatch):
    """No server a test starts asks this computer's nameservers, or reads which they are: with MAILMIND_TEST_DNS naming
    none, a domain's mail servers are none, unless `dns`."""
    monkeypatch.delenv("MAILMIND_TEST_DNS", raising=False)


@pytest.fixture
def dns(monkeypatch, _no_nameserver):
    """A fake nameserver on loopback (fakes.dns_server), the only one a domain's mail servers are asked of by the server
    a test starts, which MAILMIND_TEST_DNS names it to. Without it no test asks any."""
    from fakes.dns_server import FakeDNSServer
    with FakeDNSServer() as fake:
        monkeypatch.setenv("MAILMIND_TEST_DNS", "%s:%d" % fake.address)
        yield fake


@pytest.fixture
def microsoft(monkeypatch, world):
    """Microsoft's sign-in, a stand-in on loopback (fakes/microsoft_sign_in.py), and the world's mail servers its
    accounts have their mail at, which take the tokens it gives. Without it the app offers no sign-in with Microsoft."""
    from fakes.microsoft_sign_in import FakeMicrosoft
    with FakeMicrosoft() as fake:
        world.server.tokens = world.smtp.tokens = fake.holder
        monkeypatch.setenv("MAILMIND_TEST_SIGN_IN", f"{fake.url};{world.server.port};{world.smtp.port}")
        yield fake


@pytest.fixture(autouse=True)
def _no_local_ai(monkeypatch):
    """No server a test starts asks a model server running on this computer: the ones on this Mac are none, unless
    `local_ai`. MAILMIND_TEST_LOCAL_AI, set even when empty, tells the server which to ask in place of those there may be."""
    monkeypatch.setenv("MAILMIND_TEST_LOCAL_AI", "")


@pytest.fixture
def local_ai(monkeypatch, _no_local_ai):
    """Model servers on this Mac, the only ones asked: fake OpenAI-compatible APIs on loopback (fakes/openai_api.py) that
    take any request, named Ollama and LM Studio, with "llama.cpp" between them at a port nothing listens on. The server
    a test starts asks them, which MAILMIND_TEST_LOCAL_AI names them to (`name=url` pairs between `;`).
    Returns the fakes by name; a test sets each one's .models, or queues what it answers."""
    import socket
    from fakes.openai_api import FakeOpenAI
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        nothing = f"http://127.0.0.1:{s.getsockname()[1]}/v1"
    with FakeOpenAI(key=None) as ollama, FakeOpenAI(key=None) as lm_studio:
        canaries.provider("the fake Ollama", ollama, FakeOpenAI.KEY)
        canaries.provider("the fake LM Studio", lm_studio, FakeOpenAI.KEY)
        known = [("Ollama", ollama.url), ("llama.cpp", nothing), ("LM Studio", lm_studio.url)]
        monkeypatch.setenv("MAILMIND_TEST_LOCAL_AI", ";".join(f"{name}={url}" for name, url in known))
        yield {"Ollama": ollama, "LM Studio": lm_studio}


@pytest.fixture
def openai_api():
    """A fake OpenAI-compatible API on loopback (fakes/openai_api.py), for this test alone: its .url is the base URL a
    provider is reached at, and it takes its KEY (`.key = None` takes any, as a model on this Mac may)."""
    from fakes.openai_api import FakeOpenAI
    with FakeOpenAI() as fake:
        canaries.provider("the fake OpenAI-compatible API", fake, fake.KEY)
        yield fake


@pytest.fixture
def ai(anthropic_api, monkeypatch):
    """AI on: a key the fake API accepts. It answers each call from the call's own schema unless
    the test queues replies (anthropic_api.queue). Returns the fake, whose .requests the test can read."""
    monkeypatch.setenv("ANTHROPIC_API_KEY", anthropic_api.KEY)
    return anthropic_api


@pytest.fixture(scope="session")
def tiny_build(tmp_path_factory):
    """The folder of a build small enough to write, which needs no node (fixtures/tiny_build.py)."""
    from fixtures import tiny_build as tiny
    return tiny.write(tmp_path_factory.mktemp("tiny-build"))


@pytest.fixture(autouse=True)
def fake_keychain():
    """The login Keychain as this test has it: the guard's stand-in (support/fake_keychain.py), empty as the test begins.
    `fake_keychain.items()` is what it holds."""
    guard.KEYCHAIN.clear()
    yield guard.KEYCHAIN
    guard.KEYCHAIN.clear()


@pytest.fixture(autouse=True)
def _tripwire():
    guard.violations.clear()
    yield
    found = list(guard.violations)
    guard.violations.clear()
    if found:
        pytest.fail("the test tripwire refused: " + "; ".join(found), pytrace=False)


@pytest.fixture(scope="session")
def _new_database(tmp_path_factory):
    """A database at the newest schema, made once by the server as it starts over an empty directory (served.py)."""
    import served
    return served.new_database(tmp_path_factory.mktemp("new-database"), NOW)


@pytest.fixture
def data_dir(tmp_path, _new_database):
    """A temp directory holding this test's database, config, rules, views and audit trails. The database is a copy of one
    at the newest schema, which a server started over it finds as a start does, and support/stored.py opens while the
    test runs."""
    import shutil
    shutil.copyfile(_new_database, tmp_path / stored.NAME)
    with stored.at(tmp_path):
        yield tmp_path


@pytest.fixture(scope="session")
def world_template(tmp_path_factory):
    """The world's database, built once by the server's own sync. Tests get a copy via `world`."""
    from fixtures import world
    return world.build_template(str(tmp_path_factory.mktemp("world-template")), NOW, guard.KEYCHAIN)


def asked_about(request):
    """The corpus files a test asks the AI about (`@pytest.mark.asks_ai_about(file, ...)`): a canary in their bodies may
    go to a provider."""
    return {name for mark in request.node.iter_markers("asks_ai_about") for name in mark.args}


@pytest.fixture
def world(request, world_template, data_dir):
    """A fresh copy of the world: a running fake IMAP server holding the corpus, a fake SMTP
    server the accounts send through, a config pointing at both, and the database the server built
    from the corpus, in this test's data_dir. When the test ends, no canary of the world's (support/canaries.py: the
    accounts' passwords, the providers' keys, a phrase in a body) may be in a log, an answer or a request to an AI
    provider where it mustn't."""
    import shutil
    from fakes.imap_server import FakeIMAPServer
    from fakes.smtp_server import FakeSMTPServer
    from fixtures import world as w
    template, placed = world_template
    for suffix in ("", "-wal", "-shm"):
        p = data_dir / ("mailmind.db" + suffix)
        if p.exists():
            p.unlink()
    shutil.copyfile(template, data_dir / "mailmind.db")
    with canaries.watching(data_dir, asked_about(request)) as watch:
        with FakeIMAPServer(keychain=guard.KEYCHAIN) as srv, FakeSMTPServer() as smtp:
            assert w.populate(srv) == placed
            w.connect_smtp(srv, smtp)
            w.write_config(srv, str(data_dir), smtp)
            yield w.World(srv, placed, data_dir, smtp)
    watch.check()


@pytest.fixture
def golden(request, world, app):
    """Record exchanges with golden.record / golden.note; they are compared with (or, under
    --update-golden, written to) the test's file in tests/golden/ when the test passes. `app` is the suite's own: the
    server it started (tests/api/conftest.py, tests/e2e/browser/conftest.py)."""
    import re

    import golden as g
    rec = g.Golden(request.node.nodeid, request.config.getoption("--update-golden"),
                   subs=[(str(world.dir), "<data>"), (f"127.0.0.1:{app.port}", "127.0.0.1:<app>"),
                         (f"localhost:{app.port}", "localhost:<app>"),
                         (f"127.0.0.1:{world.server.port}", "127.0.0.1:<imap>"),
                         (f"127.0.0.1:{world.smtp.port}", "127.0.0.1:<smtp>"),
                         (world.server.cert_sha256, "<imap certificate>"),
                         (world.smtp.cert_sha256, "<smtp certificate>")],
                   ports={world.server.port: "<imap>", world.smtp.port: "<smtp>", app.port: "<app>"},
                   # An event's id is <run>-<n>, the run drawn by the server's process.
                   patterns=[(re.compile(r"\bid: [0-9a-f]{8}-(?=\d)"), "id: <run>-")])
    yield rec
    if request.node.stash.get(_CALL_PASSED, False):
        rec.verify()


@pytest.fixture(scope="session")
def browser_runtime():
    """Share one synchronous Playwright loop per pytest worker across browser suites."""
    from playwright.sync_api import sync_playwright
    with sync_playwright() as runtime:
        yield runtime
