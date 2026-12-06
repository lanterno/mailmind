"""What each signed-in person costs a webmail install in memory and threads, held to the [webmail] entries in
budgets.toml. Marked `perf`, which a run leaves out unless it asks with `-m perf` (CI's tests job does, on Linux), as it
takes a minute or two; it reads /proc, so it skips anywhere but Linux.

The served program in people mode (served.served_people) with the install's mail server on fakes
(install_mail.served_with_mail): people sign in one after another, each with a message in their INBOX, and each syncs,
so each has an App open over a database of their own and a mailbox read. At 1, 10 and 50 people signed in, and before
anyone is, the program is settled and left until the runtime's idle threads have gone (tokio lets a blocking thread go
after 10 s idle), then its /proc/<pid>/status read for its resident memory (VmRSS) and its threads, and its threads
counted by name (/proc/<pid>/task/*/comm). The cost of a person is the slope of a straight line fitted through the three
signed-in points; at 50, the memory and the threads beyond those before anyone signed in (the runtime's workers are one
a core, whatever the people) hold the install's room, as compose.yaml limits MailMind to 512 threads and processes
(pids_limit).

What this measures is the suites' program: the debug build, and no workers (the served program runs none; each `work` is
the test's), so a person's background sync, IDLE and kept connections aren't in it. It is a promise not to get worse,
not the install's real cost: deploy/measure.sh samples a live install once a minute for the pilot.

Each entry's name is here, which tests/unit/test_budgets_file.py looks for (`budgets.unread`).
"""
import collections
import os
import sys
import time
from datetime import timedelta

import pytest

import budgets
import conftest
import install_mail
import served
from fakes.oidc_server import Person
from install_mail import message, signed_in, subjects, synced

pytestmark = [
    pytest.mark.perf,
    pytest.mark.skipif(not sys.platform.startswith("linux"), reason="it reads /proc: Linux only (CI's tests job)"),
]

MEMORY_PER_PERSON = "memory_per_person_mb"
THREADS_PER_PERSON = "threads_per_person"
MEMORY_50 = "memory_50_people_mb"
THREADS_ADDED_50 = "threads_added_by_50_people"

STEPS = (1, 10, 50)
# tokio's default keep-alive for an idle blocking thread is 10 s: past it, only the threads that stay are counted.
IDLE_THREADS_GONE = 12
# mm-server, front.rs: the sign-ins everyone shares refill one every 2 s of the program's clock, which stands still here.
LOGIN_EVERY = timedelta(seconds=2)
SEED = 9000                 # the first numeric subject the people added here take, clear of the fake's own


@pytest.fixture(autouse=True)
def _keychain_shared_with_the_server(tmp_path_factory, monkeypatch):
    served.share_keychain(tmp_path_factory, monkeypatch)


@pytest.fixture
def webmail(tiny_build, tmp_path_factory):
    with install_mail.served_with_mail(tiny_build, tmp_path_factory, conftest.NOW, conftest._home) as server:
        yield server


def person(i):
    return f"person{i:02d}@example.test"


def added(server, email, sub):
    """`email` given an account with the provider and a mailbox with a message in it, as the install's admin would."""
    server.provider.people[email] = Person(str(sub), email, f"Person {sub}", f"{email}-password-for-tests")
    server.imap.add_account(email, password=None)
    server.imap.deliver(email, "INBOX", message(email, f"Welcome, {email}"))


def status(pid):
    """VmRSS in kB and Threads, from /proc/<pid>/status."""
    fields = {}
    with open(f"/proc/{pid}/status", encoding="ascii") as f:
        for line in f:
            name, _, value = line.partition(":")
            if name in ("VmRSS", "Threads"):
                fields[name] = int(value.split()[0])
    return fields["VmRSS"], fields["Threads"]


def thread_names(pid):
    """The program's threads, counted by name."""
    names = collections.Counter()
    for task in os.listdir(f"/proc/{pid}/task"):
        try:
            with open(f"/proc/{pid}/task/{task}/comm", encoding="utf-8", errors="replace") as f:
                names[f.read().strip()] += 1
        except FileNotFoundError:
            pass                # a thread that ended as it was listed
    return names


def sample(server):
    """(MB resident, threads, threads by name) once the program has settled and its idle threads have gone."""
    server.settle()
    time.sleep(IDLE_THREADS_GONE)
    kb, threads = status(server.proc.pid)
    return kb / 1024, threads, thread_names(server.proc.pid)


def slope(points):
    """The slope of the least-squares line through (x, y) points."""
    n = len(points)
    mx = sum(x for x, _ in points) / n
    my = sum(y for _, y in points) / n
    return sum((x - mx) * (y - my) for x, y in points) / sum((x - mx) ** 2 for x, _ in points)


def test_each_signed_in_person_costs_no_more_memory_and_threads_than_budgeted(webmail, tmp_path):
    rows = [(0, *sample(webmail))]
    browsers = []
    for n in STEPS:
        while len(browsers) < n:
            email = person(len(browsers))
            added(webmail, email, SEED + len(browsers))
            webmail.clock.shift(LOGIN_EVERY)
            browser = signed_in(webmail, email)
            synced(webmail, browser)
            assert subjects(browser, email) == [f"Welcome, {email}"]
            browsers.append(browser)
        assert webmail.open_apps() == n
        rows.append((n, *sample(webmail)))

    signed = [(n, mb, threads) for n, mb, threads, _ in rows if n]
    measured = {
        MEMORY_PER_PERSON: slope([(n, mb) for n, mb, _ in signed]),
        THREADS_PER_PERSON: slope([(n, threads) for n, _, threads in signed]),
        MEMORY_50: signed[-1][1],
        THREADS_ADDED_50: signed[-1][2] - rows[0][2],
    }
    for n, mb, threads, names in rows:
        print(f"{n:>3} signed in: {mb:7.1f} MB, {threads:3} threads: "
              + ", ".join(f"{name} {count}" for name, count in sorted(names.items())))
    results = tmp_path / "budgets.txt"
    results.write_text("".join(f"{name}={value:.3f}\n" for name, value in measured.items()))
    print(results.read_text(), end="")

    verdicts = budgets.verdicts(budgets.load()["webmail"], budgets.read_results(results))
    over = [(name, limit, value) for name, limit, value, verdict in verdicts if verdict != budgets.WITHIN]
    assert over == [], f"over budgets.toml's [webmail] limits (name, limit, measured): {over}"
