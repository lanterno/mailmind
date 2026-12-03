"""Shared setup for the pytest-native tests in this directory.

Before any MailMind module loads, this takes any Claude key out of the environment, sets the database key
every test and every program it starts encrypts with (MAILMIND_DB_KEY, never the Keychain's), and installs
the tripwire in support/guard.py, which puts a stand-in in the login Keychain's place. It takes every variable `mailmind.platform.environment` declares out but
the three modes the suite passes under either way (MAILMIND_WORKERS, MAILMIND_POOL and
MAILMIND_WARM_FOLDERS), so every test starts in the full profile and one that wants another sets it. With MAILMIND_HOME gone, a test that forgets data_dir lands on the repo root, and the
tripwire guards the directory it named as it guards the repo root. Every test then fails if the tripwire refused anything during
it. The API itself is a local fake (fakes/anthropic_api.py) for the whole session; it refuses
every call that lacks its key, and the `ai` fixture supplies that key. Without it there is no
key, so AI is off and nothing reaches the fake.

`data_dir` makes a fresh temp directory the app's data directory (mailmind.platform.settings)
and creates the schema there. Tests that touch the store, config, rules, views or audit trails
must use it.
"""
import contextlib
import os
import time
from datetime import datetime, timezone

import pytest

import canaries
import guard
from mailmind.platform import perimeter
from mailmind.platform import environment
from mailmind.platform.logging import stop as stop_logging
from mailmind.platform.db import database

_home = os.environ.get("MAILMIND_HOME", "")
# What a developer exported reaches no test, so each starts from the defaults. The modes the whole suite is meant to pass under
# either way are the exception, so `MAILMIND_WORKERS=account just test` runs it under a gate for each account.
_MODES = {environment.WORKERS.name, environment.POOL.name, environment.WARM_FOLDERS.name}
for _variable in environment.VARIABLES:
    if _variable.name not in _MODES:
        os.environ.pop(_variable.name, None)
os.environ["TZ"] = "UTC"            # "today" and local times must not depend on the machine
# The database key, for this process and every program a test starts: no test reaches the Keychain (the tripwire
# refuses its program), and each database a test makes is encrypted with this.
os.environ[environment.DB_KEY.name] = TEST_DB_KEY = "5e" * 32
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
    parser.addoption("--dovecot", action="store_true",
                     help="also run the tests marked dovecot, which need Docker to run Dovecot")


# The tests each run only when asked for: marker -> (option, how to ask).
_OPT_IN = {"browser": ("--browser", "just test-full"), "dovecot": ("--dovecot", "just test-dovecot"),
           "scenario": ("--e2e", "just e2e")}


def pytest_collection_modifyitems(config, items):
    for marker, (option, recipe) in _OPT_IN.items():
        if config.getoption(option):
            continue
        skip = pytest.mark.skip(reason=f"{marker} test: run with {option} ({recipe})")
        for item in items:
            if item.get_closest_marker(marker):
                item.add_marker(skip)
    _hold_to_the_ledger(items)


# The Rust server's ledger (support/rust_ledger.txt): the served tests that pass on it, one node id a line. While
# MAILMIND_TEST_LEDGER names it, every served test not on it is expected to fail, strictly, so one that starts passing
# fails the run until it is listed. `just test-rust` runs the ledger's tests; `just test-rust-all` every served test.
LEDGER_VARIABLE = "MAILMIND_TEST_LEDGER"
NOT_YET = "not on the Rust server yet"
_TESTS = os.path.dirname(os.path.abspath(__file__))


def _is_served(item):
    """A test of a server the suite starts as a program: tests/api's and tests/e2e/browser's."""
    parts = os.path.relpath(str(item.path), _TESTS).split(os.sep)
    return parts[0] == "api" or parts[:2] == ["e2e", "browser"]


def _hold_to_the_ledger(items):
    path = os.environ.get(LEDGER_VARIABLE)
    if not path:
        return
    with open(path, encoding="utf-8") as f:
        listed = {line.strip() for line in f if line.strip() and not line.lstrip().startswith("#")}
    for item in items:
        if _is_served(item) and item.nodeid not in listed:
            item.add_marker(pytest.mark.xfail(strict=True, reason=NOT_YET))
            item.stash[_OFF_THE_LEDGER] = True


@pytest.hookimpl(wrapper=True)
def pytest_runtest_makereport(item, call):
    rep = yield
    if rep.when == "call":
        # A strict xfail's body that passed reads as failed here: it still passed, and its golden file is still compared.
        body_passed = rep.passed or (rep.failed and str(rep.longrepr).startswith("[XPASS(strict)]"))
        item.stash[_CALL_PASSED] = body_passed
        if body_passed and item.stash.get(_OFF_THE_LEDGER, False):
            # A served test passes only once its teardown has compared its golden file and checked the server, so
            # the verdict waits for that: expected to fail until then.
            rep.outcome, rep.longrepr, rep.wasxfail = "skipped", None, NOT_YET
            item.stash[_PASSING_SO_FAR] = True
    elif rep.when == "teardown" and item.stash.get(_PASSING_SO_FAR, False) and rep.passed:
        rep.outcome, rep.longrepr = "failed", f"[XPASS(strict)] {NOT_YET}: add it to the ledger"
    return rep


_CALL_PASSED = pytest.StashKey[bool]()
_OFF_THE_LEDGER = pytest.StashKey[bool]()
_PASSING_SO_FAR = pytest.StashKey[bool]()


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
    """No test asks this computer's nameservers, or reads which they are: a domain's mail servers are none, unless `dns`."""
    from mailmind.accounts.adapters import mail_hosts
    monkeypatch.setattr(mail_hosts, "system_nameservers", lambda: [])


@pytest.fixture
def dns(monkeypatch, _no_nameserver):
    """A fake nameserver on loopback (fakes.dns_server), the only one a domain's mail servers are asked of: by the app in
    this process, and by a served one, which MAILMIND_TEST_DNS names it to. Without it no test asks any."""
    from fakes.dns_server import FakeDNSServer
    from mailmind.accounts.adapters import mail_hosts
    with FakeDNSServer() as fake:
        monkeypatch.setattr(mail_hosts, "system_nameservers", lambda: [fake.address])
        monkeypatch.setenv("MAILMIND_TEST_DNS", "%s:%d" % fake.address)
        yield fake


@pytest.fixture(autouse=True)
def _no_local_ai(monkeypatch):
    """No test asks a model server running on this computer: the ones on this Mac are none, unless `local_ai`, here and in a
    served app, which MAILMIND_TEST_LOCAL_AI, set even when empty, tells which to ask in place of those there may be."""
    from mailmind.assistant.adapters import local_servers
    monkeypatch.setattr(local_servers, "known", lambda: [])
    monkeypatch.setenv("MAILMIND_TEST_LOCAL_AI", "")


@pytest.fixture
def local_ai(monkeypatch, _no_local_ai):
    """Model servers on this Mac, the only ones asked: fake OpenAI-compatible APIs on loopback (fakes/openai_api.py) that
    take any request, named Ollama and LM Studio, with "llama.cpp" between them at a port nothing listens on. The app in
    this process asks them, and a served one, which MAILMIND_TEST_LOCAL_AI names them to (`name=url` pairs between `;`).
    Returns the fakes by name; a test sets each one's .models, or queues what it answers."""
    import socket
    from fakes.openai_api import FakeOpenAI
    from mailmind.assistant.adapters import local_servers
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        nothing = f"http://127.0.0.1:{s.getsockname()[1]}/v1"
    with FakeOpenAI(key=None) as ollama, FakeOpenAI(key=None) as lm_studio:
        canaries.provider("the fake Ollama", ollama, FakeOpenAI.KEY)
        canaries.provider("the fake LM Studio", lm_studio, FakeOpenAI.KEY)
        known = [("Ollama", ollama.url), ("llama.cpp", nothing), ("LM Studio", lm_studio.url)]
        monkeypatch.setattr(local_servers, "known", lambda: known)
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


@pytest.fixture(autouse=True)
def _fresh_app():
    """What the app holds between requests, made afresh for each test as a process starts with
    (mailmind.bootstrap.wiring.assemble): every context's objects new, imaplib for every account and
    nothing else offered, a cost governor that has seen no call and someone here now, no event kept,
    nothing subscribed. No test sees what another left, and none has to say which module keeps what."""
    from mailmind.bootstrap import wiring
    wiring.assemble()
    yield
    wiring.unwire()


@pytest.fixture(scope="session")
def tiny_build(tmp_path_factory):
    """The folder of a build small enough to write, which needs no node (fixtures/tiny_build.py)."""
    from fixtures import tiny_build as tiny
    return tiny.write(tmp_path_factory.mktemp("tiny-build"))


@pytest.fixture(autouse=True)
def _a_build(tiny_build, monkeypatch):
    """That build, whatever this machine has built, so `/` answers the same everywhere. A test that wants another, or none,
    sets `webroot.DIST` itself (`serve_the_build`, test_webroot.py)."""
    from mailmind.platform import webroot
    monkeypatch.setattr(webroot, "DIST", tiny_build)


@pytest.fixture(autouse=True)
def _no_log_file():
    """A test that started the app, or asked for the log file, leaves the next test's lines out of it."""
    yield
    stop_logging()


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
    """A database store.init made at the newest schema, once: running every migration took a test 40 ms."""
    from mailmind.platform import settings
    from mailmind.bootstrap.mailbox import store
    d = tmp_path_factory.mktemp("new-database")
    with settings.use(settings.Settings(home=str(d))):
        store.init()
    path = os.path.join(d, "mailmind.db")
    db = database.keyed(path)
    db.execute("PRAGMA wal_checkpoint(TRUNCATE)")
    db.close()
    return path


@pytest.fixture
def data_dir(tmp_path, _new_database):
    """A temp directory holding this test's database, config, rules, views and audit trails. The database is a copy of one
    at the newest schema, which store.init then finds as a start does."""
    import shutil
    from mailmind.platform import settings
    from mailmind.bootstrap.mailbox import store
    with settings.use(settings.Settings(home=str(tmp_path))):
        shutil.copyfile(_new_database, tmp_path / "mailmind.db")
        store.init()
        yield tmp_path


@pytest.fixture(scope="session")
def world_template(tmp_path_factory):
    """The world's database, built once by the app's own ingest. Tests get a copy via `world`."""
    from fixtures import world
    return world.build_template(str(tmp_path_factory.mktemp("world-template")), NOW, guard.KEYCHAIN)


def asked_about(request):
    """The corpus files a test asks the AI about (`@pytest.mark.asks_ai_about(file, ...)`): a canary in their bodies may
    go to a provider."""
    return {name for mark in request.node.iter_markers("asks_ai_about") for name in mark.args}


@contextlib.contextmanager
def _logged_here(watch):
    """What the app in this process logs, as its file would hold it, for the canaries' check: the app the `app` fixture
    runs logs to no file."""
    import io
    import logging
    from mailmind.platform import logging as app_logging
    out = io.StringIO()
    handler = logging.StreamHandler(out)
    handler.addFilter(app_logging.Redact())
    handler.setFormatter(app_logging.JsonFormatter())
    logger = logging.getLogger(app_logging.ROOT)
    logger.addHandler(handler)
    watch.text("what the app in the test's process logged", out.getvalue)
    try:
        yield
    finally:
        logger.removeHandler(handler)


@pytest.fixture
def world(request, world_template, data_dir):
    """A fresh copy of the world: a running fake IMAP server holding the corpus, a fake SMTP
    server the accounts send through, a config pointing at both, and the database the app built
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
    with canaries.watching(data_dir, asked_about(request)) as watch, _logged_here(watch):
        with FakeIMAPServer(keychain=guard.KEYCHAIN) as srv, FakeSMTPServer() as smtp:
            assert w.populate(srv) == placed
            w.connect_smtp(srv, smtp)
            w.write_config(srv, str(data_dir), smtp)
            yield w.World(srv, placed, data_dir, smtp)
    watch.check()


@pytest.fixture
def corpus_days():
    """The clock set to NOW and running, for a test off the `app` fixture whose answer leans on how old the world's mail
    is: the background summarizes the last 30 days alone, and the corpus is dated the day before NOW, whatever today is."""
    import time_machine
    with time_machine.travel(NOW, tick=True):
        yield


@pytest.fixture
def app(world, monkeypatch):
    """The app as `python -m mailmind serve` builds it, in this process, over this test's world and the new set of objects
    `_fresh_app` assembled, with the clock frozen at NOW. Yields an AppClient; its .clock moves the frozen time
    (clock.shift(timedelta(...)), clock.move_to(datetime)). The API and browser suites start a server as a program instead."""
    import dataclasses
    import time_machine
    import app_client
    import schema_contract
    from mailmind.bootstrap import wiring
    schema_contract.watch_reads(monkeypatch)
    monkeypatch.setattr(perimeter, "CSRF", app_client.CSRF)
    wiring.wire()                 # as wiring.start does, without starting the workers' threads
    from mailmind.platform import settings
    with time_machine.travel(NOW, tick=False) as clock:
        from mailmind.bootstrap import assistant
        assistant.governor().forget()   # someone here at NOW, not at the real time the test began
        running = app_client.RunningAsgiApp().start()
        try:
            with settings.use(dataclasses.replace(settings.current(), port=running.port)):
                client = app_client.AppClient(running.port)
                client.clock = clock
                yield client
                client.settle()
                schema_contract.verify()
        finally:
            running.stop()


@pytest.fixture
def golden(request, world, app):
    """Record exchanges with golden.record / golden.note; they are compared with (or, under
    --update-golden, written to) the test's file in tests/golden/ when the test passes."""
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
                   # An event's id is <run>-<n>, the run drawn by the server's process: this one's, or a server's the API
                   # suite started.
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
