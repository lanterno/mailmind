"""`just demo`: the whole app on fictional mail, with nothing of yours anywhere near it.

The test suite's world runs for real: three made-up accounts on the fake IMAP and SMTP servers, on loopback, with the
corpus in their folders (its dates moved up so its newest message is today), and the fake Claude API, which answers from
each call's schema. The server runs against them as it would against real servers (core/target/debug/mm-served, the
tests' launcher, with MAILMIND_TEST_LIVE: the system's clock and the background work started), in a temp data
directory that goes when it stops, its database encrypted with a key made for the run (never the Keychain's), the
accounts' passwords in the tests' stand-in for the Keychain (a file in that directory), and with the suite's tripwire
on, here and in the server: it refuses the real data files, any host off this machine and the programs that hold your
credentials. Ada's Inbox also has a report with a fictional PDF that draws, for the Document Hub's preview. The server says each refusal as "Tripwire: ..." as it stops, though the app swallows the error. Settings
finds no model server on this Mac, as the Mac app's demo finds none: the server is told there are none to ask. What a
send sends lands in the fake SMTP server, and what a filing moves moves on the fake IMAP server. A line typed at it as
it runs has mail come, or a server go silent (TYPED).

    python tests/support/demo.py [port [dist]]     # Ctrl-C ends it; `dist` is a build of the page other than web/dist
"""
import email.utils
import itertools
import os
import re
import secrets
import signal
import subprocess
import sys
import tempfile
import threading
from datetime import datetime, timezone
from email.message import EmailMessage

HERE = os.path.dirname(os.path.abspath(__file__))
TESTS = os.path.dirname(HERE)
ROOT = os.path.dirname(TESTS)
sys.path[:0] = [HERE, TESTS, ROOT]

import guard                                        # noqa: E402
guard.install()                                     # before the world keeps a password: never in the login Keychain

import fake_keychain                                # noqa: E402
from fictional_pdf import a_pdf                     # noqa: E402
from fakes.anthropic_api import FakeAnthropic      # noqa: E402
from fakes.imap_server import FakeIMAPServer       # noqa: E402
from fakes.smtp_server import FakeSMTPServer       # noqa: E402
from fixtures import world as w                    # noqa: E402

CORPUS_NOW = datetime(2026, 11, 2, 12, 0, tzinfo=timezone.utc)     # conftest.NOW, which conftest can't lend without pytest
DATE = re.compile(rb"^Date:[ \t]*([^\r\n]+)", re.I | re.M)
SERVER = os.path.join(ROOT, "core", "target", "debug", "mm-served")     # `just demo` builds it and the page first
DIST = os.path.join(ROOT, "web", "dist")


def moved_up(raw):
    """A message with its Date as far ahead as today is of the corpus's own day, so it's new enough for a first sync."""
    def now_ish(m):
        when = email.utils.parsedate_to_datetime(m.group(1).decode("ascii", "replace"))
        return b"Date: " + email.utils.format_datetime(when + (datetime.now(timezone.utc) - CORPUS_NOW)).encode()
    return DATE.sub(now_ish, raw, count=1)


def populate(server):
    for address, kind, _, extra in w.ACCOUNTS:
        server.add_account(address, kind=kind, folders=extra)
    for name, account, folder, flags, thread in w.MAIL:
        server.deliver(account, folder, moved_up(w.raw(name)), flags=flags, thread_of=moved_up(w.raw(thread)) if thread else None)
    server.deliver(w.ADA, "INBOX", a_report())


def a_report():
    """A message with a PDF that draws, so the Document Hub's preview shows pages: the corpus's own PDF is a stub that
    holds the parser's goldens and draws nothing."""
    m = EmailMessage()
    m["From"], m["To"], m["Subject"] = "Dee Park <dee@example.test>", w.ADA, "The quarterly report"
    m["Message-ID"] = "<demo-report@example.test>"
    m["Date"] = email.utils.format_datetime(datetime.now(timezone.utc))
    m.set_content("Here is the report, four pages.")
    m.add_attachment(a_pdf(pages=4, width=420, height=560), maintype="application", subtype="pdf",
                     filename="quarterly-report.pdf")
    return m.as_bytes()


TYPED = """Type a line here as it runs:
  mail         a message from Lin comes to Ada's Inbox (mail 3000: that many)
  reply        one comes in their conversation about lunch
  silent       the mail servers answer no move and no mark
  refusing     they refuse each one
  answering    they answer them again"""
CHANGES = ("UID MOVE", "UID COPY", "UID STORE")


def typed(server, lines):
    """Does what each line of TYPED says, until there are no more."""
    numbers = itertools.count(1)

    def comes(subject=None, answers=None):
        n = next(numbers)
        answers = answers or f"<none-{n}@example.test>"
        server.deliver(w.ADA, "INBOX", w.variant(
            "ada-inbox-02-lunch-confirm.eml", Message_ID=f"<demo-{n}@example.test>", Subject=subject or f"Letter {n}",
            In_Reply_To=answers, References=answers, Date=email.utils.format_datetime(datetime.now(timezone.utc))))

    for line in lines:
        match line.split():
            case ["mail"]:
                comes()
            case ["mail", many] if many.isdecimal():
                for _ in range(int(many)):
                    comes()
            case ["reply"]:
                comes("Re: Lunch on Thursday?", "<lunch-3@lin.example.test>")
            case ["silent"]:
                for command in CHANGES:
                    server.stall(command)
            case ["refusing"]:
                for command in CHANGES:
                    server.fail(command, times=None)
            case ["answering"]:
                server.clear_faults()
            case [_, *_]:
                print(TYPED, flush=True)


def listen(server):
    """Has the mail servers do what is typed at the demo. One started in the background is typed nothing, and isn't
    stopped for reading: the terminal says no instead."""
    def read():
        try:
            typed(server, sys.stdin)
        except OSError:
            pass
    signal.signal(signal.SIGTTIN, signal.SIG_IGN)
    print(TYPED, flush=True)
    threading.Thread(target=read, daemon=True).start()


def interrupted(*_):
    raise KeyboardInterrupt


def main():
    port = sys.argv[1] if len(sys.argv) > 1 else "8721"
    dist = sys.argv[2] if len(sys.argv) > 2 else DIST
    for built, how in ((SERVER, "cargo build --manifest-path core/Cargo.toml -p mm-served"), (dist, "just build-web")):
        if not os.path.exists(built):
            sys.exit(f"{os.path.relpath(built, ROOT)} isn't built: run `just demo`, or {how}")
    signal.signal(signal.SIGTERM, interrupted)
    with tempfile.TemporaryDirectory(prefix="mailmind-demo-") as home, FakeIMAPServer(keychain=guard.KEYCHAIN) as imap, FakeSMTPServer() as smtp, \
            FakeAnthropic() as claude:
        os.environ[fake_keychain.VARIABLE] = os.path.join(home, "keychain.json")   # shared with the server, which reads it
        populate(imap)
        w.connect_smtp(imap, smtp)
        w.write_config(imap, home, smtp)
        env = {**os.environ, "MAILMIND_HOME": home, "ANTHROPIC_API_KEY": FakeAnthropic.KEY, "ANTHROPIC_BASE_URL": claude.url,
               "MAILMIND_DB_KEY": secrets.token_hex(32),    # a key of its own: no Keychain
               "MAILMIND_TEST_LIVE": "1", "MAILMIND_TEST_DIST": dist, "MAILMIND_TEST_PORT": port,
               "MAILMIND_TEST_LOCAL_AI": ""}                # no model server on this Mac is asked
        print("Fictional mail only: a temp data directory, fake servers on loopback and the fake Claude API.", flush=True)
        # In a process group of its own, so Ctrl-C reaches this program alone: the server stops when its input ends,
        # having said what the tripwire refused.
        with subprocess.Popen([SERVER], cwd=ROOT, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
                              process_group=0) as serving:
            try:
                ready = serving.stdout.readline().split()
                if ready[:1] != ["ready"]:
                    sys.exit("the server didn't start")
                print(f"MailMind → http://127.0.0.1:{ready[1]}  (Ctrl-C ends it)", flush=True)
                listen(imap)
                serving.wait()
            except KeyboardInterrupt:
                pass
            finally:
                serving.stdin.close()
                try:
                    serving.wait(timeout=15)
                except subprocess.TimeoutExpired:
                    serving.kill()


if __name__ == "__main__":
    main()
