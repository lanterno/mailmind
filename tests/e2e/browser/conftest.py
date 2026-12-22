"""Browser fixtures: one Chromium (and a Firefox and a WebKit, for the tests that take `every_engine`) and one build of
the app for the session, and per test a page on the
app fixture's server (the fake IMAP world, a temporary database, the frozen clock). That server is a program the suite
starts and stops, as tests/api does (support/served.py): the Rust server behind its test launcher. A test reaches it
as tests/api's do: through the page, HTTP, the fakes and the protocol (app.clock, app.work, app.settle, app.restart),
reading the database (support/stored.py) but never reaching into the server to make it act.

The page may reach only the app's own origin: any other request is answered with an empty response
here and listed in `page.blocked`, which `clean` holds empty, so no test sends anything off the machine. The page's clock is set to the server's NOW, so "today"
means the same day on both sides. `page.problems` collects uncaught errors, console errors and
content security policy violations.
"""
import json
import os
import re
import shutil
import subprocess
from contextlib import contextmanager
from datetime import datetime, timezone
from urllib.parse import quote, urlencode, urlsplit

import pytest

import conftest
import served
import stored

SANDBOX_REFUSAL = re.compile(r"Blocked script execution in '(about:srcdoc|about:blank|[^']*/api/message/(?:body|attachment/preview)\.html\?[^']*)' because the "
                             r"document's frame is sandboxed and the 'allow-scripts' permission is not set\.")
# What Chromium says of anything a content security policy refuses.
CSP_VIOLATION = "violates the following Content Security Policy directive"


@pytest.fixture(scope="session")
def built(tmp_path_factory):
    """The app, built once for the session into a folder of its own, so a build on this machine doesn't matter."""
    out = tmp_path_factory.mktemp("dist")
    web = os.path.join(served.ROOT, "web")
    if not os.path.isdir(os.path.join(web, "node_modules")):
        pytest.skip("web/node_modules isn't installed")
    subprocess.run([shutil.which("npx"), "vite", "build", "--outDir", str(out), "--emptyOutDir"], cwd=web, check=True,
                   capture_output=True)
    return str(out)


@pytest.fixture(autouse=True)
def _keychain_shared_with_the_server(tmp_path_factory, monkeypatch):
    served.share_keychain(tmp_path_factory, monkeypatch)


@pytest.fixture
def app(request, world, built, tmp_path_factory):
    """The server, started over this test's world with its clock at NOW, serving the session's build: the app exists
    only as built."""
    with served.serving(request, world, built, tmp_path_factory, conftest.NOW, conftest._home) as server:
        yield server


def place_route(place):
    """The route a place holds, as the server keeps it, or None for one it doesn't hold. Read only: opening it would mark it."""
    with stored.read() as c:
        row = c.execute("SELECT route FROM places WHERE id=?", (place,)).fetchone()
    return None if row is None else json.loads(row[0])


def readable(route):
    """A route as the page once wrote it into its URL, which every route holding something of a person's now leaves out."""
    source, opened, query = route.get("source"), route.get("opened"), []
    kind = (source or {}).get("kind")

    def seg(text):
        return quote(text, safe="")

    if kind == "folder":
        path = f"/m/{seg(source['account'])}/{seg(source['folder'])}"
    elif kind == "search":
        path = "/search"
        query += [("q", source["q"])] + [(name, source[name]) for name in ("account", "lane", "thread", "asked") if source.get(name)]
    elif kind == "digest":
        path = f"/brief/topic/{seg(source['label'])}" if source["list"] == "topic" else f"/brief/{source['list']}"
    else:
        path = {"allInboxes": "/all", "documents": "/documents", None: "/"}.get(kind) or f"/all/{source['folder']}"
    if route.get("brief"):
        query.append(("brief", "1"))
    if opened and opened["kind"] == "thread":
        query += [("c", opened["id"]), ("ca", opened["account"])]
    if opened:
        query += [("key", opened["key"]), ("folder", opened["folder"]), ("uid", opened["uid"])]
    return path + (f"?{urlencode(query)}" if query else "")


def commanding(word, fields):
    """Says of a request whether it is a command: any, or with a `word` one of that word with these `fields`."""
    def is_it(request):
        if not request.url.endswith("/api/command"):
            return False
        sent = request.post_data_json
        return word is None or sent["command"] == word and all(sent.get(name) == value for name, value in fields.items())
    return is_it


class Page:
    """A Playwright page plus what the fence and the console saw."""

    def __init__(self, page, origin):
        self.pw, self.origin = page, origin
        self.blocked, self.problems = [], []
        self._last_word = False

    def __getattr__(self, name):
        return getattr(self.pw, name)

    def where(self, url=None, timeout=10):
        """Where the page is, or where `url` goes, written as its URL once wrote it (`/m/<account>/<folder>?key=…`), so a test
        can say what that holds: a place's route as the page sent it to the server, or the URL itself for one written as
        itself. Waits for a new place to reach the server, and fails if it never does."""
        parts = urlsplit(url or self.pw.url)
        place = re.fullmatch(r"/p/([A-Za-z0-9_-]+)", parts.path)
        if not place:
            return parts.path + (f"?{parts.query}" if parts.query else "")
        for _ in range(timeout * 20):
            route = place_route(place.group(1))
            if route is not None:
                return readable(route)
            self.pw.wait_for_timeout(50)
        raise AssertionError(f"the place {place.group(1)} never reached the server")

    def expect_where(self, pattern, present=True):
        """Wait until where the page is matches `pattern` (or, with present=False, doesn't), as `expect(...).to_have_url` would."""
        found = re.compile(pattern) if isinstance(pattern, str) else pattern
        for _ in range(200):
            now = self.where()
            if bool(found.search(now)) == present:
                return now
            self.pw.wait_for_timeout(50)
        raise AssertionError(f"{'not ' if present else ''}at {found.pattern}: at {now}")

    def hold(self):
        """Holds the page's clock, so its timers fire only as the test moves it (`clock.run_for`) and a busy machine's pause
        between two steps moves nothing. Held a second ahead of the page's now, as a time already gone can't be held at.
        Playwright reads a bare number as seconds, so a page's milliseconds go as a time."""
        now = self.pw.evaluate("Date.now()") / 1000
        self.pw.clock.pause_at(datetime.fromtimestamp(now + 1, timezone.utc))

    def commands(self, word=None, **fields):
        """The commands (`mm_app::Command`) the page sends from now on: every one, or those of one `word` that have
        these fields (`commands("flag", flag="seen")`)."""
        sent, is_it = [], commanding(word, fields)
        self.pw.on("request", lambda request: sent.append(request.post_data_json) if is_it(request) else None)
        return sent

    def expect_command(self, word, **fields):
        """Waits, as Playwright's `expect_response` does, for the answer to a command the block has the page send."""
        is_it = commanding(word, fields)
        return self.pw.expect_response(lambda response: is_it(response.request))

    def views(self, verb):
        """What the page asks its views from now on: each body of `open`, `show`, `hear` or `close`."""
        asked = []
        self.pw.on("request", lambda request: asked.append(request.post_data_json) if request.url.endswith(f"/api/view/{verb}") else None)
        return asked

    def heard_all_asked(self):
        """Returns once Playwright has told of every request the page made before this call, so a test may say one wasn't
        made. The page asks once more, and Playwright tells of its requests in the order they were made."""
        word = self.origin + "/__last_word__"
        if not self._last_word:
            self.pw.route(word, lambda route: route.fulfill(status=204))
            self._last_word = True
        with self.pw.expect_response(word):
            self.pw.evaluate("u => void fetch(u)", word)


@pytest.fixture(scope="session")
def engine(browser_runtime):
    """Each engine Playwright drives (chromium, firefox, webkit), launched the first time a test asks for it and kept for
    the session. Chromium is `setup`'s; a test asking for an engine that isn't installed is skipped, naming the command
    that installs it."""
    launched = {}

    def launch(name):
        if name not in launched:
            kind = getattr(browser_runtime, name)
            if not os.path.exists(kind.executable_path):
                pytest.skip(f"{name} isn't installed: uv run playwright install {name}")
            launched[name] = kind.launch()
        return launched[name]

    yield launch
    for browser in launched.values():
        browser.close()


@pytest.fixture(scope="session")
def chromium(engine):
    return engine("chromium")


@contextmanager
def opened(browser, app):
    """A page of the browser's on the app's origin, fenced to it, listening for problems; closed as the block ends."""
    origin = f"http://127.0.0.1:{app.port}"
    ctx = browser.new_context(viewport={"width": 1440, "height": 900}, locale="en-US", timezone_id="UTC",
                              base_url=origin)
    p = Page(ctx.new_page(), origin)

    def fence(route):
        url = route.request.url
        if url.startswith(origin + "/") or url.startswith(("data:", "blob:")):
            route.continue_()
        else:
            p.blocked.append(url)
            route.fulfill(status=200, body="")

    ctx.route("**/*", fence)
    p.pw.on("pageerror", lambda e: p.problems.append(f"pageerror: {e}"))

    def console(m):
        # The fake clock injects a script into every frame, and Chromium refuses it in a mail
        # body's frame (sandboxed without allow-scripts), saying so on the console. That refusal
        # is the sandbox working, not a fault in the page.
        if m.type != "error" and CSP_VIOLATION not in m.text:
            return
        if SANDBOX_REFUSAL.match(m.text):
            return
        # A resource that failed says which only in where the message came from.
        at = m.location.get("url") if m.text.startswith("Failed to load resource") else None
        p.problems.append(f"console.{m.type}: {m.text}" + (f" ({at})" if at else ""))

    p.pw.on("console", console)
    p.pw.set_default_timeout(10_000)
    try:
        yield p
    finally:
        ctx.close()


@pytest.fixture
def page(chromium, app):
    # Or the guide covers every page: test_guide.py says what it does.
    assert app.post("/api/preferences", {"guide_offered": True}).status == 200
    with opened(chromium, app) as p:
        p.pw.clock.install(time=datetime.now(timezone.utc))     # the app fixture froze it at NOW
        yield p


@pytest.fixture(params=["chromium", "firefox", "webkit"])
def every_engine(engine, app, request):
    """Runs the test once in each engine, on a blank page of the app's origin (no app loaded, its clock not stopped), for a
    test that has the browser itself read markup."""
    with opened(engine(request.param), app) as p:
        yield p


@pytest.fixture(params=["light", "dusk", "dark"], ids=["day", "dusk", "night"])
def every_theme(page, request):
    """Runs the test once in each theme, as `mm_theme` names it and theme.js reads it before the first paint."""
    page.pw.add_init_script(f"try {{ localStorage.setItem('mm_theme', '{request.param}'); }} catch (e) {{}}")
    return request.param
