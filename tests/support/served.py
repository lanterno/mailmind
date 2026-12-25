"""The MailMind server as the suites meet it: a program they start, on loopback, over a data directory the suite made,
that they reach only over HTTP, as the page does, and through the line protocol its launcher speaks on standard input and
output.

The program is `mm-served` (core/crates/mm-served): the Rust server (core/crates/mm-server) with a frozen clock, a
tripwire, the Keychain's stand-in and a sanitizer a test can take away, each handed to it through its seams. The suites
run the debug build, `core/target/debug/mm-served`, which `cargo build --manifest-path core/Cargo.toml -p mm-served`
makes. Nothing here is the server's code.

The suite starts it with these in its environment, beside MAILMIND_HOME and MAILMIND_DB_KEY:

    MAILMIND_TEST_NOW       the time its clock stands at, frozen (ISO 8601)
    MAILMIND_TEST_DIST      the build of the page it serves
    MAILMIND_TEST_PORT      the loopback port to listen on, when the suite restarts it; else any free one
    MAILMIND_TEST_GUARDED   folders whose data files the tripwire refuses, besides the repo root (os.pathsep between)
    MAILMIND_TEST_KEYCHAIN  the file the Keychain's stand-in keeps its items in (fake_keychain.py)
    MAILMIND_TEST_DNS       the one nameserver a domain's mail servers are asked of (`host:port`, the suite's fake on
                            loopback); with none named, none is asked and every domain's are none
    MAILMIND_TEST_LOCAL_AI  the model servers on this Mac that GET /api/ai/local asks, as `name=url` pairs between `;`
                            (the suite's fakes on loopback), in place of the ones there may be; set and empty, it asks none

It writes `ready <port>` on standard output once it answers, then reads one command a line from standard input and answers
each with one line:

    clock <ISO 8601>    ok: its clock stands at that time from now on
    work <job> <JSON>   ok once one pass of a background job has run, given the arguments in the JSON list; else
                        `failed <why>`. The jobs (core/crates/mm-testworld/src/jobs.rs): outbox (send what is due),
                        commands (carry queued changes to the mail servers), drafts (put saved drafts that are due on
                        their mail servers), snoozes (wake what is due), follow-ups (note replies and expiries), assess
                        (triage mail AI hasn't summarized), sync (one folder: ["<account>", "<folder>"]), reconcile (the
                        ghost pruner's round over one account, which yields to a user's change as it would:
                        ["<account>"]), tidy (file the day's low-priority mail, for someone who turned Tidy by itself
                        on), draft-ahead (draft one reply ahead, for someone who turned drafting ahead on), forget (what
                        went a month ago let go), backfill (fetch the bodies of up to a dozen stored messages that have
                        none, each account in turn), warm (sync the Drafts, Archive and Sent of each account asking to be
                        warmed, those due this round), retry (a try of each account whose server didn't answer), expire
                        (a round of the expiry rules: Inbox mail past its sender's shelf life goes to Trash), kicked
                        (a pass of each job above that the app asked to run now since the last, as a worker would have
                        run it then; one that takes arguments is let go)
    settle              ok once work the requests started has ended; `busy <what>` after 30 seconds
    check               ok, or `problems <JSON list>`: what its tripwire refused since the last check
    unsanitized on|off  ok: from now on the bodies the reader and its frame show (`/api/message/body`, `body.html`)
                        come back as they were given, as if the sanitizer had missed everything, and say an image was
                        held back, so the reader offers to load them; `off` sanitizes them again. The frame's sandbox
                        and its document's policy are the boundary, so a test takes the sanitizer away to show they
                        hold alone
    events              `events <id>`: the id of the last event published on the live stream, which a page that has
                        applied it has heard everything up to
    asked               `asked <JSON list>`: each name a route read of a request's body or query string since the last
                        `asked`, whether the request gave it or not, as [method, path, "body" or "query", name]; a name
                        read inside another field's value is `outer.name` (core/crates/mm-server/src/asked.rs, which
                        only this launcher's build records)
    (end of input)      it stops and exits

The server runs without the workers that would sync and sweep on their own, so an answer depends only on what the suite
sends: requests, and a worker's pass when it says (`work`).

`served_people` starts it as a webmail install's instead (people mode): MAILMIND_SIGN_IN_ISSUER names the suite's fake
provider (fakes/oidc_server.py), and its home holds only the install's key and the people who sign in, each in a folder
of their own with a database of their own (no MAILMIND_DB_KEY). Nobody is signed in as it starts: a test signs a person
in (`sign_in`, app_client.py), and its requests then carry their session. It answers `clock`, `settle`, `work` (a pass
in every open App), `check`, `asked` (the front's admin and sign-in routes' names among them), `open`, which answers `open <n>`: how many people's Apps are open (`open_apps`), and `reconcile [start]`, one run of
reconcile against the issuer's directory, which answers what it did (`reconcile`).
"""
import contextlib
import json
import os
import select
import subprocess
import time

import canaries
import ports
import schema_document
from app_client import CSRF_META, AppClient

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
SERVER = os.path.join(ROOT, "core", "target", "debug", "mm-served")
BUILD_IT = "cargo build --manifest-path core/Cargo.toml -p mm-served"
# The name a webmail install the suites start is reached by from beyond this machine; they reach it on loopback.
PUBLIC_NAME = "webmail.example.test"


def command():
    """The program the suites run: the launcher's debug build in this worktree."""
    if not os.access(SERVER, os.X_OK):
        raise RuntimeError(f"the suites run the Rust server, and {SERVER} isn't built: run `{BUILD_IT}` at the repo root")
    return [SERVER]


class ServerClock:
    """The served program's frozen clock, with this process's beside it (`local`, a time_machine traveller's coordinates,
    or None for a run that reads no time of its own), so the test's own sums of dates come out as the server's do."""

    def __init__(self, served, local, now):
        self._served = served
        self._local = local
        self.now = now

    def move_to(self, when):
        if self._local is not None:
            self._local.move_to(when)
        self.now = when
        self._served.ask("clock " + when.isoformat())

    def shift(self, delta):
        self.move_to(self.now + delta)


class Served(AppClient):
    """The program, started with `start` and stopped with `stop`; requests as AppClient sends them, with the CSRF token the
    page it served carries."""

    def __init__(self, env, now, local_clock, log_path, provider=None):
        super().__init__(0)
        self.env = env
        self.log_path = log_path
        self.proc = None
        self.csrf = None
        self.clock = ServerClock(self, local_clock, now)
        self.provider = provider        # in people mode, the fake provider people sign in through; else None

    def start(self, port=0):
        # A port of the suite's own, never one the system hands out, so a restart finds it still free (ports.py).
        port = port or ports.quiet_port()
        env = {**self.env, "MAILMIND_TEST_NOW": self.clock.now.isoformat(), "MAILMIND_TEST_PORT": str(port)}
        with open(self.log_path, "ab") as log:
            self.proc = subprocess.Popen(command(), cwd=ROOT, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                         stderr=log, text=True, bufsize=1)
        ready = self._line(timeout=60)
        if not ready.startswith("ready "):
            raise AssertionError(f"the server didn't start: {ready!r}; {self.output()}")
        self.port = int(ready.split()[1])
        self.origin = f"http://127.0.0.1:{self.port}"
        if self.provider is not None:
            # People mode: nobody is signed in, and the page asks to sign in first. A restart signs everyone out.
            self.provider.send_back_to(self.origin)
            self.cookies.clear()
            self.csrf = None
            return self
        page = self.get("/")
        found = CSRF_META.search(page.body.decode("utf-8", "replace")) if isinstance(page.body, bytes) else None
        if found is None:
            raise AssertionError(f"the page at / carries no CSRF token (status {page.status})")
        self.csrf = found.group(1)
        return self

    def _line(self, timeout):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            ready, _, _ = select.select([self.proc.stdout], [], [], max(0.0, deadline - time.monotonic()))
            if ready:
                line = self.proc.stdout.readline()
                if not line:
                    raise AssertionError(f"the server ended (status {self.proc.wait()}); {self.output()}")
                return line.rstrip("\n")
        raise AssertionError(f"the server said nothing for {timeout}s; {self.output()}")

    def output(self, lines=40):
        """Where the server's output is, and its last lines, so a failure says why in the test's own report."""
        try:
            with open(self.log_path, "rb") as log:
                last = log.read().decode("utf-8", "replace").splitlines()[-lines:]
        except OSError as e:
            last = [f"(unread: {e})"]
        return f"its output is in {self.log_path}, ending:\n" + "\n".join(last)

    def ask(self, command_line, timeout=60):
        """One command of the protocol; the server's one-line answer must be ok."""
        answer = self.answer(command_line, timeout)
        if answer != "ok":
            raise AssertionError(f"{command_line.split()[0]}: {answer}")

    def answer(self, command_line, timeout=60):
        """One command of the protocol, and the server's one-line answer, whatever it is."""
        try:
            self.proc.stdin.write(command_line + "\n")
            self.proc.stdin.flush()
        except BrokenPipeError:
            raise AssertionError(f"the server had ended (status {self.proc.wait()}); {self.output()}") from None
        return self._line(timeout)

    def high_water(self):
        """The id of the last event the app published (`<run>-<n>`): a page that has applied it has heard everything."""
        said = self.answer("events")
        if not said.startswith("events "):
            raise AssertionError(f"events: {said}")
        return said.split(" ", 1)[1]

    def request(self, method, path, body=None, headers=None):
        # The token this server's page carries.
        return super().request(method, path, body, {"X-CSRF-Token": self.csrf, **(headers or {})})

    def sign_in(self, email, password=None, next_path=None, provider=None):
        """`email` signed in through the fake provider this server signs people in through (app_client.py's)."""
        return super().sign_in(provider or self.provider, email, password, next_path)

    def open_apps(self):
        """In people mode, how many people's Apps are open."""
        said = self.answer("open")
        if not said.startswith("open "):
            raise AssertionError(f"open: {said}")
        return int(said.split(" ", 1)[1])

    def reconcile(self, start=False):
        """In people mode, one run of reconcile (the one as the install starts with `start`): what it did, in counts."""
        said = self.answer("reconcile start" if start else "reconcile")
        if not said.startswith("reconcile "):
            raise AssertionError(f"reconcile: {said}")
        return json.loads(said.split(" ", 1)[1])

    def asked(self):
        """Each name a route read of a request since the last call, as {(method, path, "body" or "query", name)}."""
        said = self.answer("asked")
        if not said.startswith("asked "):
            raise AssertionError(f"asked: {said}")
        return {tuple(one) for one in json.loads(said.split(" ", 1)[1])}

    def work(self, job, *args):
        """One pass of a background job, as a worker would run it: outbox, commands, drafts, snoozes, follow-ups,
        assess, tidy, forget, backfill, warm, expire, sync with the account and folder, or reconcile with the account
        (the module's docstring says what each does)."""
        self.ask(f"work {job} {json.dumps(list(args))}", timeout=120)

    def settle(self, timeout=30):
        self.ask("settle", timeout=timeout + 30)

    def check(self):
        """What the server's tripwire refused since the last check fails the test."""
        self.ask("check")

    def unsanitized(self, on=True):
        """From now on the bodies the reader and its frame show come back as they were given, as if the sanitizer had
        missed everything, and say an image was held back; `on=False` sanitizes them again. The frame's sandbox and its
        document's policy are the boundary, and this shows they hold alone. A restart sanitizes them again."""
        self.ask("unsanitized " + ("on" if on else "off"))

    def stop(self):
        if self.proc is None:
            return
        proc, self.proc = self.proc, None
        try:
            proc.stdin.close()
        except BrokenPipeError:                             # it had ended, which what asked it next has said
            pass
        try:
            proc.wait(30)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()
            raise AssertionError(f"the server didn't stop when its input ended; {self.output()}") from None
        finally:
            proc.stdout.close()

    def restart(self):
        """The server stops and starts again on the same port: only what it stored remains."""
        with self.stopped():
            pass

    @contextlib.contextmanager
    def stopped(self):
        """The server stopped while the test changes what it stores, as the world was made before it started, and
        started again over that on the same port. A running server is never written to behind its back."""
        port = self.port
        self.stop()
        try:
            yield
        finally:
            self.start(port)


@contextlib.contextmanager
def serving(request, world, dist, tmp_path_factory, now, guarded, extra=None):
    """A suite's `app`: the server started over this test's world, serving the page built in `dist`, with its clock
    frozen at `now` and the world's folder syncs handed to it, then settled, checked and stopped as the test ends. What
    its own checks refused during the test fails the test, as does a JSON answer that doesn't fit the schema
    api/openapi.json gives its route and status (schema_document.py), and its tripwire guards `guarded` as well as the
    repo root.
    A test that asks for `ai` has the key in the server's environment before it starts, one that asks for `dns` the
    fake nameserver's address, one that asks for `local_ai` the fake model servers on this Mac, and one that asks for
    `microsoft` the fake sign-in's. `extra` is more of its environment: MAILMIND_PUBLIC_NAME, say.

    `now` and `guarded` come from the suite's conftest, which imports tests/conftest.py as pytest collects it: imported
    here, during a test, it would run again and clear the environment the session set up."""
    import time_machine
    for named in ("ai", "dns", "local_ai", "microsoft"):
        if named in request.fixturenames:
            request.getfixturevalue(named)
    env = {**os.environ, "MAILMIND_HOME": str(world.dir), "MAILMIND_TEST_DIST": str(dist),
           "MAILMIND_TEST_GUARDED": guarded, **(extra or {})}
    log = tmp_path_factory.mktemp("server") / "server.log"
    canaries.log_file(log)                  # the world's canaries are never in what the server says
    with time_machine.travel(now, tick=False) as local:
        server = Served(env, now, local, log).start()
        world.sync = lambda account, folder: server.work("sync", account, folder)
        schema_document.violations.clear()
        try:
            yield server
            server.settle()
            server.check()
            schema_document.verify()        # each JSON answer the test got fits api/openapi.json
        finally:
            server.stop()


@contextlib.contextmanager
def served_people(dist, tmp_path_factory, now, guarded, extra=None, client_secret=None):
    """A suite's webmail install: the server started in people mode over a home of its own, serving the page built in
    `dist`, with its clock frozen at `now`, signing people in through a fake provider (fakes/oidc_server.py) that
    starts with it and is the server's `.provider`; then settled, checked and stopped, as `serving`'s is. Its home holds
    the install's key (MAILMIND_INSTALL_KEY_FILE), and the fake Keychain the OAuth client's secret, as an install's
    sealed items would; MAILMIND_DB_KEY is left out, as each person's database has a key of its own. `extra` is more of
    its environment, and `client_secret` the OAuth client's secret in the fake's place, for a test whose `extra` names
    another provider (the real Stalwart's). The suite's conftest shares the Keychain stand-in's file with the server
    (`share_keychain`)."""
    import time_machine
    from fakes.oidc_server import FakeOIDC
    with time_machine.travel(now, tick=False) as local:
        server = {}
        with FakeOIDC(redirect=f"https://{PUBLIC_NAME}/auth/callback", now=lambda: server["it"].clock.now) as provider:
            with served_install(dist, tmp_path_factory, now, guarded, provider, provider.issuer,
                                client_secret or FakeOIDC.SECRET, local, extra) as server["it"]:
                yield server["it"]


@contextlib.contextmanager
def served_install(dist, tmp_path_factory, now, guarded, provider, via, client_secret, local=None, extra=None):
    """The server started in people mode over a home of its own, as `served_people` has it, signing people in through
    `provider`: anything with the `issuer` it names and `send_back_to`, told the server's origin as it starts (the fake
    provider, or Stalwart in tests/stalwart). `via` is its back channel (MAILMIND_SIGN_IN_VIA), and `client_secret` the
    OAuth client's, which the fake Keychain holds as an install's sealed item would. `local` is this process's
    time_machine traveller, moved with the server's clock, or None for a run whose own clock goes on as it does."""
    import secrets
    import guard
    folder = tmp_path_factory.mktemp("webmail")
    home = folder / "home"
    home.mkdir()
    key_file = home / "install-key"
    fd = os.open(key_file, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o400)
    with os.fdopen(fd, "w") as f:
        f.write(secrets.token_hex(32) + "\n")
    guard.KEYCHAIN.add("oauth-client-secret", client_secret, replace=True)
    log = folder / "server.log"
    canaries.log_file(log)
    env = {**os.environ, "MAILMIND_HOME": str(home), "MAILMIND_TEST_DIST": str(dist),
           "MAILMIND_TEST_GUARDED": guarded, "MAILMIND_SIGN_IN_ISSUER": provider.issuer,
           "MAILMIND_SIGN_IN_VIA": via, "MAILMIND_SIGN_IN_CLIENT": "mailmind-webmail",
           "MAILMIND_PUBLIC_NAME": PUBLIC_NAME, "MAILMIND_INSTALL_KEY_FILE": str(key_file), **(extra or {})}
    env.pop("MAILMIND_DB_KEY", None)
    env.setdefault("MAILMIND_TEST_LOCAL_AI", "")       # set and empty: no model server on this Mac is asked
    server = Served(env, now, local, log, provider=provider)
    server.home = home
    server.start()
    schema_document.violations.clear()
    try:
        yield server
        server.settle()
        server.check()
        schema_document.verify()        # each JSON answer the test got fits api/openapi.json
    finally:
        server.stop()


def share_keychain(tmp_path_factory, monkeypatch):
    """The Keychain stand-in in a file the server reads too. A suite's autouse fixture names it, so it is named before
    the world puts the accounts' passwords in it."""
    import fake_keychain
    monkeypatch.setenv(fake_keychain.VARIABLE, str(tmp_path_factory.mktemp("keychain") / "keychain.json"))


@contextlib.contextmanager
def over(home, now, dist=None):
    """The server started over the data directory `home` with its clock at `now`, for a fixture that has it make
    something there (a new database, the world's) before any test runs; stopped, having settled and checked itself, as
    the block ends. It serves `dist`, or a build small enough to write (fixtures/tiny_build.py), in a folder of its own
    beside nothing of the home's. Its log is `server.log` in a folder of its own too, so the home holds only what the
    server stores."""
    import shutil
    import tempfile
    from fixtures import tiny_build
    aside = tempfile.mkdtemp(prefix="mm-served-")
    try:
        env = {**os.environ, "MAILMIND_HOME": str(home), "MAILMIND_TEST_GUARDED": "",
               "MAILMIND_TEST_DIST": str(dist) if dist else tiny_build.write(os.path.join(aside, "dist"))}
        env.setdefault("MAILMIND_TEST_LOCAL_AI", "")       # set and empty: no model server on this Mac is asked
        server = Served(env, now, None, os.path.join(aside, "server.log")).start()
        try:
            yield server
            server.settle()
            server.check()
        finally:
            server.stop()
    finally:
        shutil.rmtree(aside, ignore_errors=True)


def new_database(home, now):
    """An empty database at the newest schema in `home`, which the server makes as it starts over a directory that has
    none: its path, the write-ahead log folded in, so the file alone can be copied."""
    import stored
    with over(home, now):
        pass
    path = os.path.join(str(home), stored.NAME)
    stored.checkpoint(path)
    return path
