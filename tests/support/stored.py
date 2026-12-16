"""The test's database, read and written directly: SQLCipher's file in the test's data directory, opened with the key
the suite gave every program it starts (MAILMIND_DB_KEY, conftest's TEST_DB_KEY). Nothing here is the server's code. A
test reads through it while the server runs, and writes only while the server is stopped (`with app.stopped():`), as
the world was made before it started.

    c = stored.conn()             # the current test's database, rows by column name; the caller commits and closes
    with stored.read() as c: ...  # the same, closed when the block ends
    with stored.write() as c: ... # in a transaction: committed if the block ends, gone if it raises
    stored.q("SELECT ...", arg)   # a SELECT's rows as dicts

Which database is the test's: the fixture that makes the data directory names it (`stored.at(directory)`) for as long as
the test runs, and no name is left behind when it ends.

The few writers are the statements the server's own store runs, kept here as plain SQL, so a test seeds a row as the
server would have left it. tests/golden/schema_v<N>.sql pins the schema they are written against.
"""
import contextlib
import os
import pathlib

from sqlcipher3 import dbapi2

TEST_KEY = "5e" * 32                    # conftest's TEST_DB_KEY, for a process that set no MAILMIND_DB_KEY
NAME = "mailmind.db"
PLAINTEXT_HEADER = b"SQLite format 3\x00"

Row = dbapi2.Row
Error = dbapi2.Error
IntegrityError = dbapi2.IntegrityError
OperationalError = dbapi2.OperationalError

_homes = []                             # the data directories named, the current test's last


@contextlib.contextmanager
def at(directory):
    """The data directory whose database `conn` opens, for the length of the block."""
    _homes.append(str(directory))
    try:
        yield
    finally:
        _homes.pop()


def home():
    """The current test's data directory."""
    if not _homes:
        raise RuntimeError("no data directory is named: the test needs the data_dir fixture, or a world")
    return _homes[-1]


def path():
    """The current test's database file."""
    return os.path.join(home(), NAME)


def _key(with_key=None):
    """The statement that keys a connection: a raw 32-byte key, so SQLCipher derives nothing from it."""
    key = with_key or bytes.fromhex(os.environ.get("MAILMIND_DB_KEY") or TEST_KEY)
    if len(key) != 32:
        raise ValueError("a database key is 32 bytes")
    return f"PRAGMA key = \"x'{key.hex()}'\""


def keyed(where, with_key=None, read_only=False, **kwargs):
    """A bare connection to the encrypted database file at `where`, keyed with the tests' key unless another is given,
    and checked: a plaintext file, or one the key opens nothing in, raises. `read_only` opens it so that nothing can
    write through it."""
    where = os.fspath(where)
    with contextlib.suppress(OSError), open(where, "rb") as f:
        if f.read(len(PLAINTEXT_HEADER)) == PLAINTEXT_HEADER:
            raise ValueError(f"the database at {where} isn't encrypted")
    # A URI escapes the path: a #, ? or % in the directory's name would end or bend it.
    target = pathlib.Path(where).resolve().as_uri() + "?mode=ro" if read_only else where
    c = dbapi2.connect(target, uri=read_only, **kwargs)        # by the module's name: the tripwire wraps it (guard.py)
    try:
        c.execute(_key(with_key))
        c.execute("SELECT count(*) FROM sqlite_master").fetchone()
    except BaseException:
        c.close()
        raise
    return c


def conn():
    """A connection to the current test's database: rows readable by column name, a minute's wait for a lock, and
    foreign keys enforced, as the server opens it. The caller commits what it wrote and closes it."""
    c = keyed(path(), timeout=60)
    c.row_factory = Row
    c.execute("PRAGMA journal_mode=WAL")
    c.execute("PRAGMA busy_timeout=60000")
    c.execute("PRAGMA foreign_keys=ON")
    return c


@contextlib.contextmanager
def read():
    """A connection to read through, closed when the block ends."""
    c = conn()
    try:
        yield c
    finally:
        c.close()


@contextlib.contextmanager
def write():
    """A connection holding the write lock: committed if the block ends, rolled back if it raises, and closed."""
    c = conn()
    try:
        c.execute("BEGIN IMMEDIATE")
        yield c
        c.commit()
    finally:
        c.close()                       # what never committed goes with it


def checkpoint(where):
    """Fold the database's write-ahead log into its file, so the file alone is the whole of it and can be copied."""
    c = keyed(where)
    try:
        c.execute("PRAGMA wal_checkpoint(TRUNCATE)")
    finally:
        c.close()


def q(sql, *args):
    """A SELECT's rows, as dicts."""
    with read() as c:
        return [dict(r) for r in c.execute(sql, args)]


rows = q    # what some tests call it


def document(name):
    """The text the document `name` holds, as it was written, or None when there is none."""
    found = q("SELECT body FROM documents WHERE name=?", name)
    return found[0]["body"] if found else None


# ── what the server's store runs, as plain SQL ──────────────────────────

def get_message(c, pk):
    """A message's row, and `snooze_until`, when `snoozes` says it wakes, if it's snoozed."""
    return c.execute("""SELECT m.*, z.until AS snooze_until FROM messages m
                        LEFT JOIN snoozes z ON z.message_key=m.message_key AND z.folder=m.folder
                        WHERE m.pk=?""", (pk,)).fetchone()


def get_uidvalidity(c, account, folder="INBOX"):
    r = c.execute("SELECT uidvalidity FROM sync_state WHERE account=? AND folder=?", (account, folder)).fetchone()
    return r["uidvalidity"] if r else None


def set_scan_state(c, account, folder, state):
    """How much of the folder a scan has read: 'never', 'recent-by-date', 'recent' (the highest UIDs, as
    before #121) or 'synced'."""
    c.execute("""INSERT INTO sync_state(account,folder,scan_state) VALUES(?,?,?)
                 ON CONFLICT(account,folder) DO UPDATE SET scan_state=excluded.scan_state""", (account, folder, state))


def save_summary(c, pk, summary, importance, category, action, model, created_at, served_by=None, prompt_version=None,
                 outcome=None):
    """What the AI said of a message, as a round of triage leaves it: kept under the message's key, which outlives its
    copies. A row with no key keeps nothing."""
    row = c.execute("SELECT message_key FROM messages WHERE pk=?", (pk,)).fetchone()
    if row is None or row["message_key"] is None:
        return
    c.execute(
        """INSERT INTO assessments (message_key,summary,importance,category,action,model,created_at,
                                    served_by,prompt_version,outcome)
           VALUES (?,?,?,?,?,?,?,?,?,?)
           ON CONFLICT(message_key) DO UPDATE SET
            summary=excluded.summary, importance=excluded.importance,
            category=excluded.category, action=excluded.action,
            model=excluded.model, created_at=excluded.created_at,
            served_by=excluded.served_by, prompt_version=excluded.prompt_version, outcome=excluded.outcome""",
        (row["message_key"], summary, importance, category, action, model, created_at, served_by, prompt_version, outcome))


_MOST = 2**63 - 1                       # the largest count of tokens or cost the ledger holds
_SPEND = f"""
INSERT INTO ai_usage(day, feature, model, served, outcome, calls, input_tokens, output_tokens,
                     cache_write_tokens, cache_read_tokens, cost_micros, last_ts)
VALUES (?, ?, ?, ?, ?, ?, 0, 0, 0, 0, ?, ?)
ON CONFLICT(day, feature, model, served, outcome) DO UPDATE SET
  calls = calls + excluded.calls,
  cost_micros = MIN(cost_micros + excluded.cost_micros, {_MOST}),
  last_ts = MAX(last_ts, excluded.last_ts)
"""


def record_spend(day, feature, model, served, outcome, cost_micros, ts, calls=1):
    """One AI call in the usage ledger, as the server counts one that used no tokens: `cost_micros` (US dollars ×
    1,000,000) against the local date `day` (YYYY-MM-DD)."""
    with write() as c:
        c.execute(_SPEND, (day, feature, model, served, outcome, calls, cost_micros, ts))


def queue_command(c, row):
    """A change in the queue (`mail_commands`), as the server leaves one before its worker carries it out: its id."""
    return c.execute(
        """INSERT INTO mail_commands(account,idempotency_key,kind,message_id,src_folder,dest,
             params,state,next_attempt_at,created_at)
           VALUES(:account,:idempotency_key,:kind,:message_id,:src_folder,:dest,
             :params,'queued',:next_attempt_at,:created_at) RETURNING id""", row).fetchone()["id"]


def mark_pending_removal(c, pk, command):
    """Leave message `pk` out of every list while the queued move `command` takes it away."""
    c.execute("UPDATE messages SET pending_removal=? WHERE pk=?", (command, pk))


def push_undo(c, entry, created_at):
    """One entry on top of the undo stack, as a single action leaves it (a JSON string, in no group)."""
    c.execute("INSERT INTO undo_entries(grp, entry, created_at) VALUES(NULL,?,?)", (entry, created_at))
