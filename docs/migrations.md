# Schema migrations

The database's code is `mm-store` (`core/crates/mm-store`); `App::assemble` readies the database through
`mm-server/src/database_version.rs`.

- The driver is SQLCipher's build of SQLite, which encrypts the file and its log ([security.md](security.md#at-rest)),
  through `rusqlite`. The database is opened only through `mm_store::Store`, which keys the connection with a `DbKey`
  before anything reads it, and the same key opens every other database file: a backup, the upgrade check's copy, an
  export. A file the key doesn't open is refused (`Refusal::KeyDoesNotFit`), never opened as it is: SQLCipher can't
  tell a wrong key from a file that is no database of its own.

- `Store::open` opens every connection, keyed, and `migrate` makes a new file its owner's alone (and takes back one from before, with its
  log): WAL, `synchronous=FULL` with `fullfsync` (a commit
  survives a power cut, because `delivered` and `applied` are exactly-once gates),
  `busy_timeout` 60 s, `foreign_keys=ON`, which the cascades depend on, and `temp_store=MEMORY`, so what a
  big sort holds of the mail never lands in a temp file.
- No transaction stays open across a network call, since a write held while a server answers keeps every other
  writer waiting. Commit before talking to a server: a block of work is a closure that ends before the server is asked
  anything, as the ports say (`mm_mailbox::command_ports`, `mm_mailbox::sync_ports`, `mm_compose::sending_ports`).
- A use case holds no SQL and never runs a connection by hand. Its crate says what it needs of the database in a port
  (`CommandStore` with its `Tx` in `mm_mailbox::command_ports`, the `Book` in `mm_compose::sending_ports`), and
  `mm-store` implements the port over `Database::read` and `Database::write`, one connection a block. `Database::write`
  takes `BEGIN IMMEDIATE` up front, commits as the block returns and rolls back if it
  fails. Those a process asks for go in the order it asked: of two marks of a message, the later is the one it keeps.
  The order is read and let go, then the network, then a short write. A loop that commits midway is a block for each
  commit. A block that writes only sometimes reads first and opens a write only if there is something to do, unless what it
  read decides what it writes, where the read belongs in the write.
- `mm_store::migrate::MIGRATIONS` is a list of `Migration`s, each with the `version` it brings a database to and the
  function it runs, run against `PRAGMA user_version`. The schema at version 51 is the one the Python app left, frozen
  in `mm-store/src/schema_v51.sql` as its database stores it (`migrate::BASE`). Never edit that file. A schema change is a
  new `Migration` at the end of `MIGRATIONS`, one version after the last, as `m52_draft_answers` is.
- Migrations are **append-only**. Never renumber or delete one — the version number is
  the on-disk contract, and a retired feature leaves a migration that does nothing behind.
- `Database::ready` makes and upgrades the database (`mm_store::migrate`, from `App::assemble` through
  `mm-server/src/database_version.rs`). Over a data directory with none it makes one at version 51 from
  `schema_v51.sql`, with what `BASE_SEEDS` seeds, the pragmas `Store::open` sets and its owner's files, after the
  SQLite check (`migrate::sqlite_fits`); with no
  key in `MAILMIND_DB_KEY` or the Keychain either, it makes the key first and keeps it in the Keychain
  (`database_version::key`). `mm-store`'s
  `tests/make.rs` dumps what it made and compares it with the golden schema, `tests/golden/schema_v<N>.sql`, byte for
  byte, and `tests/version.rs` fails unless the one golden there is named for the newest version: rename it, with the
  new schema in it, in the commit that adds migration N.
  From 52 on it runs `MIGRATIONS`, each in a `BEGIN IMMEDIATE` of its own that
  sets its version, after a backup (`mm_store::backup`). A database older than 51, or one with tables and no version,
  is refused and left as it is, and over one newer than its last migration the core says it is behind. The core
  says both in a person's words, as sentences, since the Mac app's window shows them as they are: an older one was
  left as it is, and a newer one needs the newest MailMind (`database_version::said`). So does a key it can't have
  (the Keychain has none to a database that is there, didn't answer, or wouldn't keep a new one, or holds what isn't
  a key): it says what to do (Start Fresh, or unlock the Keychain), and `mailmind-server` adds on the command line
  that `MAILMIND_DB_KEY` gives the key in the Keychain's place (`database_version::on_the_command_line`).
- `migrate` runs the base schema in one write transaction that sets the version too, then each pending migration, each in a transaction of its
  own (`BEGIN IMMEDIATE`) that sets its version too, so one that fails leaves the database as it
  was before it, and the next start runs it again. A migration gets the connection inside that transaction. It never
  commits or rolls back: one that ends the transaction itself is refused.
- Each must still be idempotent; `Database::ready` runs on every process start. A database with no
  migration to run is left alone, and the base schema runs only over a file with no tables and no version.
  Idempotent means at its place in the
  history (`mm-store`'s `tests/upgrade.rs` runs each twice there): run again over what it left, it leaves the same.
- A migration that builds a table afresh says so in its `rebuilds`: the upgrade check
  reports `rebuilt` rather than a change of count. The check leaves out the search index's own tables (`msg_fts_data` and the like).
- A migration that ends a table says so in its `retires`. The upgrade check then reports it
  as retired rather than as rows lost, and `mm-store`'s `tests/upgrade_check.rs` holds it to that. One that carries what it ends over to another table says so in its `fills`:
  the check reports that table's growth as `carried over`, and its shrinking is
  still a loss.
  One that takes rows on purpose says so in its `trims`, with the query that counts them beforehand (a table may be taken from by more than one): the check passes exactly that many gone, and fails one more.
- Before it migrates a database it didn't just make, `migrate` backs it up with SQLite's backup API
  to `backups/mailmind-v{N}-{UTC time}.db` beside it, encrypted with the same key and readable by its owner only, keeping the
  newest 3 (`mm-store/src/backup.rs` says how to roll back). Without the copy nothing is migrated.
- `mailmind-server db check-upgrade [--db PATH]` (`just db-check-upgrade`, `mm_store::upgrade_check`) migrates a read-only copy and
  prints only per-table row counts and integrity verdicts. A foreign-key problem the database
  already held (an orphaned body or summary from before foreign keys were on) is reported by
  table and passes; one the migrations add fails. It exits 0 when every check passed, 1 when one didn't or it couldn't
  start (its settings, the install's key file), and 2 only when there was nothing it could check. The owner runs it on the real database before
  an upgrade; no agent does.
- `mailmind-server db compact [--db PATH]` and `db rethread [--db PATH]` (`mm_store::maintenance`) change the database
  itself, and only one at this build's version: an older one is the next start's to upgrade first. `compact` is
  `VACUUM` and a truncating checkpoint, so a full disk or a server that is writing leaves the file as it was;
  `rethread` regroups each account's copies in one write block (`Threader::regroup`), moving what is kept under a
  thread that another absorbs. Each prints sizes and counts only, and exits as `check-upgrade` does.
- `msg_fts` keeps no copy of the mail (`content=''`, `contentless_delete=1`, SQLite 3.43 or newer, which
  `migrate::SQLITE_NEEDED` says and `Database::ready` checks). Read rowids and ranks from it and columns from `messages`; its own columns read as NULL, and `snippet()`
  and `highlight()` have nothing to work on.
