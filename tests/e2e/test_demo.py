"""`just demo` as a program: the app comes up on the fictional world and on nothing else, not even a model server running
on this machine, and takes its data with it."""
import os
import re
import signal
import socket
import subprocess
import sys
import time
from urllib.parse import urlencode

import guard
from app_client import AppClient
from contract import copy_of
from fixtures import tiny_build

ROOT = guard.ROOT


def free_port():
    with socket.create_server(("127.0.0.1", 0)) as s:
        return s.getsockname()[1]


def until(proc, what, met):
    """What `met` answers once it is something, as the demo runs."""
    deadline = time.monotonic() + 60
    while True:
        assert proc.poll() is None and time.monotonic() < deadline, what
        try:
            if found := met():
                return found
        except OSError:
            pass
        time.sleep(0.1)


def wait_for_mail(app, proc):
    def every_accounts():
        app.csrf = app.page_token()
        rows = app.rows("inboxes", grouped=False)
        return rows if len({row["account"] for row in rows}) == 3 else None
    return until(proc, "the demo's mail never came", every_accounts)


def test_the_demo_runs_on_the_fictional_world_and_leaves_nothing(tmp_path, tmp_path_factory):
    port = free_port()
    dist = tiny_build.write(str(tmp_path_factory.mktemp("dist") / "dist"))     # `just demo` serves web/dist, built first
    env = {k: v for k, v in os.environ.items() if k not in ("ANTHROPIC_API_KEY", "MAILMIND_HOME", "MAILMIND_DB_KEY")}
    proc = subprocess.Popen([sys.executable, "tests/support/demo.py", str(port), dist], cwd=ROOT, text=True,
                            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                            env={**env, "TMPDIR": str(tmp_path)})
    try:
        app = AppClient(port)
        rows = wait_for_mail(app, proc)
        assert all(row["account"].endswith("@example.test") for row in rows)
        assert all(row["sender_address"].endswith((".test", ".example")) or "example" in row["sender_address"] for row in rows)
        assert app.get("/api/digest").json["send_accounts"]
        assert app.get("/api/ai/local").json == {"ok": True, "servers": []}   # and none asked: see below
        # The Document Hub's PDF draws: Ada's report, opened, previews as its pages.
        [report] = [copy_of(row) for row in rows if row["subject"] == "The quarterly report"]
        [part] = app.get("/api/message/body?" + urlencode(report)).json["attachments"]
        preview = app.get("/api/message/attachment/preview.html?" + urlencode({**report, "part_id": part["part_id"]}))
        assert preview.status == 200 and preview.body.count(b"data:image/png;base64,") == 3, preview.body[:300]
        # What is typed at it is done: mail comes, some of it in the conversation about lunch, and moves are refused.
        print("mail 2\nreply\nrefusing", file=proc.stdin, flush=True)

        def named(subject):
            return [row for row in app.rows("inboxes", grouped=True) if row["subject"] == subject]
        [letter] = until(proc, "the letters never came", lambda: named("Letter 2"))
        until(proc, "the reply never came", lambda: named("Re: Lunch on Thursday?")[0]["count"] == 3)
        assert app.file("archive", copy_of(letter)).status == 200
        until(proc, "the move was never refused", lambda: app.get("/api/pending").json["stuck"] == 1)
        assert [p.name for p in tmp_path.iterdir()][0].startswith("mailmind-demo-")
        proc.send_signal(signal.SIGINT)
        assert proc.wait(timeout=20) in (0, -signal.SIGINT, 130)
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
    out = proc.stdout.read() if proc.stdout else ""
    assert re.search(rf"MailMind → http://127\.0\.0\.1:{port}", out)
    # The demo's server says each refusal as it stops, swallowed or not.
    assert "Traceback" not in out and "Tripwire" not in out and "panicked" not in out, out
    assert list(tmp_path.iterdir()) == []
