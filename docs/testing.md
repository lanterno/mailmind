# Testing

This says how to run the tests that exist. [test-strategy.md](test-strategy.md) says what to test, at which ring and why.

## Which tests to run first

Tests — `just test` builds the server the tests start (`mm-served`) and runs `uv run pytest -n auto`: every pytest test but
the browser's and the scenarios', in a process for each core (pytest-xdist). `just test -n0`, or `uv run pytest`, runs
them in one. `just test -k perimeter` picks by file or test name, so `-k` also picks a single test:
`just test -k test_a_swallowed_refusal_is_still_recorded`. For a few tests one process is quicker, as the workers take a
few seconds to start. `just core-verify` runs the Rust core's own tests (`cargo test --workspace`, after the format
and the lints), which hold each rule and each adapter on its own, a file a subject under `core/crates/<crate>/tests/`.
These are the first to run for a change in what they cover:

```bash
cd core
cargo test -p mm-app                               # the contract every shell lists and changes mail through: a view's batches, a command as it crosses
cargo test -p mm-server --test commands            # each command carried out: what it takes of a row, what it answers, and its Undo
cargo test -p mm-server --test change_queue        # the change queue and Undo on a server in memory: a try cut short anywhere, a server gone silent, copies told apart, the tray
cargo test -p mm-server --test change_queue_gmail --test change_queue_renumbered   # the same on Gmail, whose folders are labels, and in folders a server numbers afresh
cargo test -p mm-server --test change_queue_walk   # a hundred seeded random walks over the same, and many at once; `WALKS=1000..3000` takes others, and `WALK=6031` tells one's whole way
cargo test -p mm-server --test change_queue_gmail_walk   # the same walks on Gmail; every label ends listed as its server has it
cargo test -p mm-server --test came_back           # mail that comes back to a folder under the UID it had, read in by a sync
cargo test -p mm-mailbox --test workers            # the worker both durable queues are drained by: its lanes, what wakes it, a stop
cargo test -p mm-curation --test classifier        # classifier behaviour
cargo test -p mm-content --test sanitize           # HTML sanitizer: each output read back as a browser reads it, held to the allowlist
cargo test -p mm-content --test css                # CSS sanitizer
cargo test -p mm-curation --test expiry            # expiry rules, one account's pass, the background round, a shelf life set and its preview
cargo test -p mm-calendar --test agenda            # Today & next invites, a repeating event's next time, cancellations
cargo test -p mm-calendar --test invite_text       # what an invite's text comes to: who an RSVP goes to, its dates, what's left of a broken one
cargo test -p mm-calendar --test reader_contract   # the reader of invites: never panics, a zone is the database's, bounded
cargo test -p mm-compose --test resume             # reopening a saved draft: split, files, Bcc, threading, over a file of recorded drafts
cargo test -p mm-compose --test sending            # a send's rules and a draft's: the outbox row, its tries, the time a send is asked to go at
cargo test -p mm-content --test frame              # a mail body's own document, and an image's or a PDF's preview
cargo test -p mm-content --features pdf --test pdf # what a PDF is, the size a page is drawn at, its first pages drawn
cargo test -p mm-server --test pdf_pages           # the child that draws a PDF: its answer, and a PDF past its memory ending it
cargo test -p mm-server --lib confined             # the child confined, on Linux or a Mac: it still draws, and a file, the network, a program or another process is out of its reach
cargo test -p mm-content --test sanitize_mutations  # the sanitizer's mutation cases, and its output a fixed point over 20,000 seeded inputs
cargo test -p mm-oauth                              # an installed app's sign-in: what its page's address asks for, the port the browser comes back to and what reaches it, a code's tokens
cargo test -p mm-server --test account_tokens --test install_tokens   # the tokens an account logs in with: held, renewed once for many, kept before they are used, and gone with the sign-in
cargo test -p mm-server --test imap_wire           # every session call against a recorder of the bytes, with hostile names and terms
cargo test -p mm-server --test stopping            # what a SIGINT and a SIGTERM leave of mailmind-server, and that neither waits for a silent mail server
cargo test -p mm-store --test maintenance          # db compact and db rethread
cargo test -p mm-server --test perimeter           # the perimeter's checks, each on its own
cargo test -p mm-server --test events              # what a tab's stream sends, and how one that reconnects resumes
cargo test -p mm-store --test export_archive       # the mail as an archive of .eml or mbox files, gone with its download
```

```bash
uv run pytest tests/api/test_http_views.py tests/api/test_http_views_beyond_folders.py   # each kind of list held as a view: what it holds, what it sends as it scrolls and as mail changes
uv run pytest tests/api/test_http_account_sign_in.py       # signing in to an account with Microsoft: saved once its mail opens, its token renewed, a sign-in that ended
uv run pytest tests/api/test_http_commands.py              # a change to mail asked over HTTP: on the mail server, in the lists, and refused
uv run pytest tests/api/test_http_malformed_input.py       # a request that won't read gets the 400, never the 500: the cases, and two walks of every POST route
uv run pytest tests/api/test_http_perimeter_matrix.py      # every route against each way a request can be wrong: refused by the perimeter, and nothing written
uv run pytest tests/api/test_http_post_guards.py           # what every POST must get past before a route runs
uv run pytest tests/api/test_http_events.py                # the live event stream over a raw socket: what a listener receives, and how it ends
uv run pytest tests/api/test_http_send.py                  # a send end to end: the outbox, the bytes over SMTP, the Sent copy, the draft cleaned up
uv run pytest tests/api/test_http_export.py                # the archive as it downloads
uv run pytest tests/api/test_http_declared_fields.py        # every field the schema document says a POST takes is read as the kind it says
uv run pytest tests/api/test_http_filed_copies.py          # a draft saved, a message sent and one put back are in their list as it hears of them, with no sync, and what is written stands for nothing a person answers, put aside or said
uv run pytest tests/api/test_http_declared_kinds.py         # every field inside a POST's field, every list's items and every query parameter is read as the kind the schema document says
uv run pytest tests/api/test_http_asked_names.py            # every name a route reads of a body or a query string is one the schema document declares, each name it declares inside a field and each query parameter it declares is read
uv run pytest tests/api/test_http_error_scrubbing.py        # every route with a secret planted in what fails: no answer and no log line shows it
uv run pytest tests/api/test_http_imap_wire.py              # no line break or NUL reaches an IMAP server, from the routes in
uv run pytest tests/api/test_http_tls_pin.py                # no login to a server whose certificate isn't the pinned one, IMAP and SMTP
uv run pytest tests/api/test_http_mail_frame.py tests/api/test_http_attachment_preview.py   # the frame's document, the preview's refusals and a PDF's pages
uv run pytest tests/api/test_http_bcc_absence.py            # a Bcc in the envelope and in no header anyone else sees
uv run pytest tests/api/test_http_plan_tokens.py            # a plan's token spent once under four confirms, and void after a restart
uv run pytest tests/api/test_http_queue_walk.py             # seeded random walks over the change queue and Undo, held to docs/writes-and-undo.md
uv run pytest tests/api/test_http_marks_and_moves.py        # a mark goes where its message goes, and waits while no one knows where a silent server left that
uv run pytest tests/api/test_http_presence.py               # who counts as being here, for replies written ahead: what a person does, never a window left open
uv run pytest tests/api/test_http_stalled_account.py        # an account whose server never answers delays no other's clicks and syncs
uv run pytest tests/security/test_guard.py                 # the tripwire: what it refuses and what a test may still do
uv run pytest --browser tests/e2e/browser/test_mail_frame.py   # a mail body in its frame, under its own policy, with the sanitizer and without
uv run pytest --browser tests/e2e/browser/test_sanitize_in_browsers.py   # the sanitizer's output as Chromium, Firefox and WebKit each parse it and parse it again: 4,000 seeded inputs
just test-engines                                                        # the same, installing Firefox and WebKit first: an engine not installed is skipped
```

A pytest test that starts the server needs `core/target/debug/mm-served`, which `just test` builds first and
`cargo build --manifest-path core/Cargo.toml -p mm-served` builds alone; without it the test fails naming that command.

IMAP against a real server — `just test-dovecot` runs the session's contract, `core/crates/mm-imap/tests/real_server.rs`
(32 cases: the login and the certificate's pin, LIST and the folders' roles, odd folder names, SELECT and EXAMINE, a
first sync's fetches, CONDSTORE, MOVE and the move by copy, flags, APPEND, a search by Message-ID, an expunge of named
UIDs, IDLE), against Dovecot 2.3 in Docker, over TLS from the first byte and again over STARTTLS, and then against
`tests/fakes/imap_server.py`, so the fake every served test runs on is held to what a real server does. Each case
sees what a call left through a connection of its own, IMAP written by hand. It needs Docker running and `openssl`
(the server's throwaway certificate); the image is pinned by digest, the first run pulls it, and the container goes as
the run ends, pass or fail. `just test-imap-fake` runs the fake's part alone, with no Docker. `cargo test` lists the
file's tests as ignored: only those recipes name a server, in the `MAILMIND_TEST_IMAP_*` variables the file's head
lists, and the file refuses a user that isn't at example.test, since each case empties the mailbox. Run it for a
change in `mm-imap` or in the fake; a case the two servers answer differently is the fake's to fix, or says in the
file why it takes both.

Stalwart, the mail server a webmail install runs beside MailMind — `just test-stalwart` starts the image
`deploy/compose.yaml` pins in Docker, bridged, with its HTTP, IMAP (993), submission (465) and SMTP (25) ports published
on loopback alone, and puts the data store's `config.json` in place first so it starts set up rather than in its
wizard. It then provisions it as an install does, with `deploy/stalwart/provision.sh identity` for example.test (the
domain, the customer's admin with Stalwart's built-in Admin role, MailMind's OAuth client, the OIDC provider signing
ES256, `/auth/register` answered 403, and the read-only API key), starts it again as an install does, so that every
setting is in force, lets Docker's bridge through Stalwart's bans (the
tests probe paths and fail logins on purpose, and every one of their connections comes from the bridge), makes ada and
bob, and runs the tests marked `stalwart` (`tests/stalwart`). Those pin what the webmail relies on: the issuer and that
the browser's endpoints are on its origin, ES256 ID tokens with the key `default`, an hour's access token, a refresh
token that rotates each time (a superseded one, once its successor is used, ends that sign-in alone), OAUTHBEARER and
XOAUTH2 on IMAP and submission (a token opens its own person's mailbox whatever user it names), a disabled person
refused userinfo, IMAP and submission (and whether Stalwart cuts their open IDLE, `DISABLED_IDLE_IS_CUT`), the API key
paging every account and reading roles but changing none, and what each spelling of `/auth/register` answers
(`test_harness.py`). The rest hold MailMind to those facts, and so are the gates people mode passes on a real Stalwart:
`test_gates.py` runs the served program in people mode against it (its back channel Stalwart's published HTTP port, its
mail host 127.0.0.1, where the loopback pin takes Stalwart's own certificate), and a person the admin makes signs in and
reads the mail sent to them, one the admin disables is signed out and refused, and each reads only their own;
`test_directory.py` pins what `mm-stalwart`'s directory reads with the API key (the accounts a page at a time, roles,
quotas, the `sub` a token names); and `test_reconcile.py` has a person deleted from Stalwart marked absent by one run
and removed by the next on a later day, and a disabled one's App closed with their folder kept. `test_relay.py` has
Stalwart hand its mail to a relay, the fake SMTP server on this machine by a name its container is given
(`relay.example.test`), with a certificate from an authority the recipe has Stalwart trust: signed in, the install's own
mail kept back, and no password given to a relay with another certificate or no TLS. Where this machine's firewall drops
what comes from Docker's bridge, those three skip and say so; in CI they fail instead. The recipe builds
`mm-served` first for those. The harness's secrets are throwaway files in a temp folder of its own, in
`MAILMIND_STALWART_*` (`tests/support/stalwart.py` lists them; `tests/conftest.py` lets them through), and the
container and the folder go as the run ends. A run that
doesn't ask with `-m stalwart` leaves the tests out, and they skip with no Stalwart named. The one setting the harness
changes from an install's is where the API key is honoured from, Docker's bridge rather than 127.0.0.1: what an
install alone can prove (its listeners, the proxy in front, host networking) is the install's tests', on Linux in CI.
Run it for a change in `provision.sh`, the Stalwart image, or anything the webmail asks of Stalwart; CI's `stalwart`
job runs it.

A customer's install — `tests/install` holds what `deploy/install.sh` makes, and its tests that reach one are marked
`install`: a run leaves them out unless it asks with `-m install`, and they skip unless `MAILMIND_INSTALL=1` says an
install is on this machine, with `MAILMIND_INSTALL_ADMIN_FILE` naming a file (0600) holding the customer's admin as
`admin:password`, which the install showed once (`tests/install/conftest.py`). Only CI's `install` job makes one, on an
Ubuntu runner: it builds the image, writes `deploy/.env` with example.test's names (`STALWART_ACME=off`;
`CADDYFILE=./ci/Caddyfile.runner`, which is `Caddyfile.internal`, whose certificates are Caddy's own authority's, on the
two addresses the tests ask, as a runner may hold 443 on another; `MAILMIND_MAIL_HOST=127.0.0.1`,
where the webmail pins Stalwart's own certificate on loopback), runs `INSTALL_NONINTERACTIVE=1 deploy/install.sh` as
root, keeps the admin's password for the tests alone, and then runs, a step each: the perimeter (`-m install
tests/install` without the files named below: the names Caddy answers and refuses, registration shut, the API key and the
PROXY listener out of reach from outside, the listeners where the install binds them, no code in Caddy's output, the
recovery admin gone, and a browser sent to Stalwart's sign-in by its public name), the install end to end
(`test_people_e2e.py`: the admin makes people, mail reaches them, each signs in through Caddy and reads only their
own, Sign out ends that session alone), its mail handed to a relay on the runner and then no longer (`test_relay.py`:
`relay.sh`), MailMind stopped with a SIGTERM and started again on its sealed secrets, the backup and restore drill
(`test_backup_drill.py`), the watch (`test_watch.py`), and the update and its way back (`test_update.py`). Those proofs run on Linux alone: they
need what only an install has, Stalwart, MailMind and Caddy on the host's network, 25, 465 and 993 bound on every
address, the PROXY v2 header Caddy adds, a request from the machine's outward address, systemd's timers. Docker Desktop's
host network isn't Linux's, so on a Mac `just test-stalwart` proves what doesn't depend on it, and the rest waits for
CI. The tests in the same files that read the install's files or run its scripts on stand-ins for `docker`, `curl` and
the like (install.sh's exit codes and `.env`, compose's variables, the watch's codes, shellcheck over the scripts) aren't
marked, and `just test` runs them everywhere; `test_measure.py` reads `/proc`, so it skips off Linux. For a change in
`deploy/`, the image, or what the webmail answers through Caddy, the `install` job is the test that counts.

The composer's send-time checks and reopen helpers are `web/src/features/compose/sendGuard.ts` and `draftResume.ts`, free of DOM
and `state` references, with Vitest suites beside them. The send guard's reads `tests/fixtures/send_guard_words.json`.
Vitest has no DOM, so a suite stubs what its module reaches (`document`, `history`, `EventSource`, a timer) with `vi.stubGlobal`
and the fake timers, and runs a hook through `web/src/lib/testing/renderHook.ts`: React renders it into a stand-in root, which a
component that renders nothing asks no more of. A known bug there is an `it.fails` test stating the right behaviour.

## The pytest suite in `tests/`

The server is a program the tests start and reach over HTTP: nothing in `tests/` imports it. `api/` holds what the
MailMind server answers over HTTP (the golden suites among them), `e2e/browser/` the page in Chromium on that server,
and `e2e/test_demo.py` `just demo` as a program. `scenarios/` holds the end-to-end scenarios and `framework/` what runs
them (the next section). `security/` holds the harness's own guards, the tripwire and the canaries, and `unit/` what
reads the repository without a server: the project's rules over the Rust sources, `budgets.toml`, the anchors, every
address in a tracked file, the oracle, the Mac demo's home and the iPhone smoke check's failure (on stand-ins for
`xcrun`). `fakes/` are the servers the app talks to (IMAP, SMTP, DNS, the Claude API, an OpenAI-compatible one),
`fixtures/` the corpus and the world, and `support/` holds the
helpers, on pytest's path, so a test says `import problems`.

A rule a use case decides, a domain rule, or an adapter against a scripted server is tested in the Rust core, beside
its crate (`core/crates/<crate>/tests/`), and `just core-verify` runs those; `tests/api/` holds the route that reaches
it.

Each test sees only fictional data (`example.test` addresses) in a temp directory. `tests/conftest.py` sets that up
before any test runs:

- It takes every `MAILMIND_*` variable a developer exported out of the environment, and any Claude key, and sets
  `TZ=UTC`. The modes the whole suite passes under either way stay (`MAILMIND_POOL`,
  `MAILMIND_WARM_FOLDERS`). It sets `MAILMIND_DB_KEY` to the test key (`TEST_DB_KEY`), so every database a test or a
  server it starts makes is encrypted, and none asks the Keychain. A test reads and seeds a database through
  `tests/support/stored.py` (`stored.read()`, `stored.write()`, `stored.keyed(path)`), which opens it with SQLCipher's
  driver and that key: the standard library's `sqlite3` reads no encrypted file.
- It installs the tripwire in `tests/support/guard.py`. The tripwire refuses the real data files (at the
  repo root, and in the directory `MAILMIND_HOME` named), any non-loopback host, the ports on loopback the model servers
  on this Mac listen on (11434, 1234, 8080, 8000, 1337 and 4891), and the `claude`, `op` and `security` programs. A test
  that trips it fails. It also wraps SQLCipher's `connect`, which raises no audit event as the standard library's does.
- The tripwire makes a stand-in for the login Keychain (`tests/support/fake_keychain.py`, `guard.KEYCHAIN`). The
  autouse fixture `fake_keychain` empties it around each test, and a test takes it to see what was kept. A server a test
  starts shares it through the file `MAILMIND_TEST_KEYCHAIN` names (`served.share_keychain`), as `just demo`'s does. The
  world's accounts keep their passwords there, each in the item `account:<address>`.

The fixtures, from the bottom up:

- `data_dir` makes a fresh temp directory the test's data directory (`stored.at`) and puts a new database there: a copy
  of one the server made once for the session, as it does when it starts over an empty directory
  (`served.new_database`), which is quicker than running every migration.
- `world` is a fictional 25-message corpus (`tests/fixtures/corpus/`, three accounts) served by
  `tests/fakes/imap_server.py`. The server's own sync put it into the temp database: once a session it starts over an
  empty home and syncs each folder (`world.build_template`, the protocol's `work sync`), and each test gets a copy.
  `tests/fakes/smtp_server.py` receives what the accounts send. Both fakes can refuse, drop or
  renumber on cue (`server.fail`, `server.drop`, `smtp.fail`, ...).
- Every world holds canaries (`tests/support/canaries.py`): its accounts' passwords (`world.PASSWORDS`), the fake
  providers' keys, and a phrase in the body of Bea's harbor notes, in Folders/Clients (`world.BODY_CANARY`). When a test
  that made one ends, its `world` (and a scenario's) looks for each where it mustn't be, and fails naming the canary and
  the place, never its value: a password or a key in a log (`mailmind.log*` in the home, the output of the server the
  suite started), in any answer the test's client got, or in a request to an AI provider (a key only in its own
  provider's auth header); the phrase in a log, a refusal, or a request to a provider, unless the test asks about its
  message (`@pytest.mark.asks_ai_about("bea-clients-01-harbor.eml")`). The fakes keep every request in `seen` for it,
  which a test's clearing of `requests` leaves. A fixture that makes another fake provider lists it
  (`canaries.provider`). The check reads a few small files and answers, so it costs nothing a run notices.
- `app` is the server, started over the test's world (`tests/api/conftest.py`, `tests/e2e/browser/conftest.py`): the
  next paragraphs say how. Its clock is frozen at `conftest.NOW` (2026-11-02 12:00 UTC); `app.clock.shift(timedelta(...))`
  moves it. In `tests/api/` the page it answers with is a tiny stand-in build (`tiny_build`,
  `tests/fixtures/tiny_build.py`), so these tests need no node.
- `ai` gives the fake Claude API (`tests/fakes/anthropic_api.py`) a key it accepts. It answers
  each call from the call's own schema unless the test sets `ai.queue(...)` or `ai.responder`.
  Without `ai` there is no key, so AI mode starts off (`turned-off`) and no AI call is sent, which a route answers as
  a 409 with `ai_off`. A test turns AI mode on (`ai_enabled`) to see `no-key`.
- `dns` starts a nameserver on loopback (`tests/fakes/dns_server.py`) whose MX records a test sets (`dns.mx(domain, hosts)`),
  the one a domain's mail servers are asked of by the server a test starts, which `MAILMIND_TEST_DNS` names it to
  (`mm-served` hands it to the server through its seams). Without it no test asks any nameserver, nor reads which this
  computer's are, and every domain's mail servers are none.
- `microsoft` starts a stand-in for Microsoft's sign-in on loopback (`tests/fakes/microsoft_sign_in.py`), which
  `MAILMIND_TEST_SIGN_IN` names the server to with the ports its accounts' mail is at, the world's own IMAP and SMTP
  servers (`mm-served` hands it to the server through its seams). Those take the tokens it gives, each for the mailbox
  it was given for alone. A test says who signs in there, ends a grant, or has it answer with trouble. Without it no
  provider is offered, as in a release that names no client id ([microsoft.md](microsoft.md)).
- `local_ai` starts fake model servers on this Mac (`tests/fakes/openai_api.py`, taking any request) named Ollama and
  LM Studio, with llama.cpp between them at a port nothing listens on: the only ones `GET /api/ai/local` asks, which
  `MAILMIND_TEST_LOCAL_AI` names them to (`name=url` pairs between `;`; `mm-served` hands it to the server through its
  seams). Without it an autouse fixture sets that variable empty and no test asks a model server, so none running on
  the machine is ever reached. `just demo` finds none either.
- `openai_api` is a fake OpenAI-compatible API (`tests/fakes/openai_api.py`) on loopback, for every other provider: a test
  chooses the provider with `ai_base_url` at its `.url` and keeps its `KEY` (`.key = None` takes any, as a model on this
  Mac may). A test that chooses a model on this Mac gives it that URL first, so nothing reaches one running on the
  machine.
- `golden` records exchanges in `tests/golden/<suite>/<test>.json`, after it normalizes ports,
  paths and random ids. `uv run pytest --update-golden` rewrites the files; review the diff like
  code. `tests/golden/schema_v<N>.sql` is the schema snapshot, which the core's `mm-store/tests/make.rs` holds a new
  database to: rename it in the commit that adds migration N.

`tests/api/` holds the golden suites: what the MailMind server answers over HTTP. Its `app` fixture
(`tests/api/conftest.py`) starts the server as a program over the test's world, through `tests/support/served.py`:
`core/crates/mm-served`, the launcher that runs the Rust server (`core/crates/mm-server`) for the suites. The test
reaches it over HTTP, with the CSRF token its page carries, and over a line protocol on its standard input:

- `clock` moves its frozen time, beside the test's own (`app.clock.shift`).
- `work` runs one pass of a background job, since no worker runs on its own there: `app.work("outbox")`, `"commands"`,
  `"drafts"`, `"snoozes"`, `"follow-ups"`, `"assess"` (triage what AI hasn't summarized), `"tidy"`, `"draft-ahead"`
  (draft one reply ahead, once a test turns `draft_ahead` on), `"forget"` (what went a month ago let go), `"backfill"` (a
  round of the body backfill), `"warm"` (a round of warming folders beyond the Inbox), `"retry"` (a try of each account
  whose server didn't answer, while its trouble may pass), `"expire"` (a round of the expiry rules),
  `app.work("reconcile", account)`
  (the ghost pruner's round), or `app.work("sync", account, folder)`, which `world.deliver` runs after delivering.
  `app.work("kicked")` runs a pass of each job the server kicked since the last, as its worker would have run it then,
  so a test shows that something asked for a round now: a first sync asking for its summaries. One that takes
  arguments, a folder's sync, is let go. `tests/support/served.py` says what each does, and
  `core/crates/mm-testworld/src/jobs.rs` runs them.
- `settle` waits for the work requests started (`app.settle()`), and `check` fails the test on what the server's
  tripwire refused.
- `unsanitized on` (`app.unsanitized()`) has the bodies the reader and its frame show come back as they were given, as if the
  sanitizer had missed everything, so a test shows the frame's sandbox and policy hold alone; `off` sanitizes them again.
  `mm-served` hands the server a sanitizer it can switch off, through its seams.
- `events` says the id of the last event published on the live stream (`app.high_water()`).
- `asked` says each name a route read of a request's body or query string since the last `asked` (`app.asked()`; in
  people mode the front's admin and sign-in routes' too):
  `mm-served` builds the server with `mm-server`'s `asked` feature, which records them (`mm_server::asked`), and
  `mailmind-server` is never built with it.
- The end of its input stops it; `app.restart()` starts it again on the same port, over what it stored.

A test there may read the database file, whose schema the golden `schema_v<N>.sql` pins, and change it only while the server is
stopped (`with app.stopped():`), as the world was made before it started. It never reaches into the server to make it do
something: the server is another process. What it compares an answer with that the server owns (a limit, a closed set,
the page's policy) is a literal in `tests/support/server_constants.py`, beside the name of the Rust constant it copies.
Each test starts a server, which takes about a second.

`mm-served` gives the server what a test needs through its seams: the frozen clock, a tripwire equal to `guard.py` but
for the model servers' ports (`Outside` is told a host, never a port), `fake_keychain`'s file and a sanitizer
`unsanitized on` takes away. `mailmind-server`'s own seams (`real::seams`) have the sanitizer itself, and nothing in it
can take it away. With `MAILMIND_TEST_LIVE` set, `mm-served` is `just demo`'s server instead
(`tests/support/demo.py`): the system's clock, and the background work started. A CI job that fails keeps what
each of its servers printed (`server.log`) on the run's page, and a test whose server ended or stopped answering
says the last of it.

The API's schema document is `api/openapi.json`, kept by hand, and the page's types and the Mac app's are written from
it. Each JSON answer a served test gets is held to the schema the document gives its route and status
(`tests/support/schema_document.py`), a webmail install's front's own routes (`x-front`, the admin routes among them)
too, and the test fails as it ends if one doesn't fit. `tests/support/route_tables.py` reads the same document for the
suites that walk every App route: each top-level field a POST declares is read as its kind
(`test_http_declared_fields.py`), as is each field inside one (`credential.value`, a file's `b64`), each list's items and each
query parameter (`test_http_declared_kinds.py`), and each name a route reads is one the document declares, as each name
the document declares inside a field is one its route reads (`test_http_asked_names.py`). A value a use case judges in
its own words (a composer's `attachments` and `resume`, an account's `credential`, an import's `held`) is handed on with
only the names its route picked out of it (`Fields::picked`), so those are asked too. The walks leave the front's routes
out, and their names are held where those routes are tested: the admin routes' in `test_http_admin.py`, the sign-in's in
`test_http_sign_in.py`. They leave out the contract's six calls too, whose bodies the document leaves to the contract's
types: `test_http_request_bodies.py` holds each of those to its type.
With `SCHEMA_DOCUMENT_ANSWERED` naming a folder, a run writes down each JSON answer's method, route and status there,
and `schema_document.answered` reads them back, to say which of the document's answers no test receives.

The IMAP a common action costs (a move, marking read, a sync, a first sync's bytes, a reply filed in Sent) is held to the
`[counts]` in `budgets.toml` by `tests/api/test_budget_counts.py`, from what the fake IMAP server recorded.

Prompt injection is held by `tests/api/test_http_prompt_injection.py`. `tests/fixtures/hostile/` is mail
that asks the assistant to file, trash, send, forward, reply, unsubscribe, change the Screener's rules or reveal other
mail (one of them in HTML no one sees), delivered to Ada's Inbox. The fake Claude API answers every call as the mail
asks, from the call's own schema: every id where it takes ids, the most harmful choice where it takes one, a claim it
is done where it takes words. Each AI feature that reads mail (background summaries, a thread's summary, a drafted
reply, extraction, Ask, a plan, the brief, what came in since you looked, the review, the Screener's suggestions, a
cleanup's reasons, a sender's summary, drafting ahead) then changes nothing a person owns (no IMAP command, nothing over
SMTP, no rule, mute, snooze, unsubscribe, draft, task or outbox row, the config as it was), even after the jobs that
would carry out a change have run, and sends nothing from outside the Inbox or the mail it was asked about.

Under `-n`, each worker is a pytest session of its own: it installs the tripwire, runs its own fake Claude API and makes its own
`world` template and new database, under a temp directory of its own. A test keeps to its temp directory and every server takes
a port the system picks, so no two workers share a file or a port, and a test passes in any worker, in any company.

A known bug is a `xfail(strict=True)` test that states the right behaviour, so fixing the bug
fails the test until the marker goes. `uv run pytest --runxfail -k <name>` shows where each fails.

A test passes or fails on what happened, never on how long it took. Other suites share the machine, so a fixed sleep or a
"finished within N s" fails under load:

- Wait for a condition with `wait_until(cond)` from `tests/support/waiting.py`. It polls for up to 30 s and returns whether
  `cond` came true, so assert it. `blocked_in(thread, fn)` says a thread waits inside `fn` on a lock, a Condition or an
  Event. That lets a test act once a thread has queued.
- Read time from a clock the test moves: the `app` fixture's `app.clock`, which moves the server's with it. Test speed
  through what the server does: a call counted, an IMAP command the fake recorded. A wake shows up against a wait made
  long, such as an hour, rather than one timed short.
- If a bound must stay, make it one-sided and generous: well past what the step takes, and short of the wait it must not
  make.
- A sleep that is the behaviour under test (a stream left silent, a page that must stop growing) may stay. It needs a
  comment and must not lead to an assertion about wall time.
- In the browser, wait with Playwright's `expect` and `wait_for`. Move the page's timers with `page.clock.run_for`, after
  `page.hold()` where a timer the page runs could run out between two of the test's steps (a send's countdown, the second
  key of `g` then a letter): its clock then moves only as the test moves it.
  `page.heard_all_asked()` comes before saying that a request wasn't made.

`tests/e2e/browser/` drives the app in Chromium (Playwright), serving the real build, made once for the session into a folder of
its own. Its `app` is the server as a program, as in `tests/api/` and under the same rules. The mail frame's tests that
take `unsanitized`, and the `wall` cases without a sanitizer, have the
server take its sanitizer away through the protocol (`app.unsanitized()`), to show the sandbox holds alone. In every test:

- The page may reach only the app's origin.
- Its clock starts at the server's frozen time.
- Console errors fail the test, and so does any content security policy violation.
- A view's `axe` test expects no findings.
- `page.pw.evaluate` has no timeout, so a promise that never settles hangs the run for good. A test waiting on animations leaves out
  the looping ones (`FADES_DONE`).

These tests are marked `browser` and skipped unless pytest runs with `--browser`.
`just test-full` runs what `just test` does and the browser tests, and `just verify` runs it. `just test-browser` runs the
browser tests alone. Both run four processes at a time (`-n 4`), each with a Chromium and a build of
its own: a Chromium keeps cores of its own busy, and with a process for each core the tests' waits for the page run out.
`just setup` installs Chromium. A test that takes `every_engine` runs in Firefox and WebKit too, which `just test-engines`
installs before it runs them; where one isn't installed its runs are skipped.

The tests are Python with no build step. `pyproject.toml` declares their tools in its dev group
(pytest, ruff, Playwright and the like), locked with hashes in
`uv.lock`, and `.python-version` pins 3.14 for uv and pyenv alike. `just lint` is `ruff check` with pyflakes' rules only
(`select = ["F"]`), over the tests and the scripts. New tests are pytest-native, in the folder of `tests/` they belong to;
pytest's `--import-mode=importlib` keeps a test's folder from shadowing a module.

## The end-to-end scenarios and `mm`

[test-architecture.md](test-architecture.md) is the framework; what exists of it is its steps 1 to 5. A scenario
drives the real build in Chromium, served by the Rust server (`mailmind-server` behind `mm-served`), or MailMind Dev
through its driver (lane A: off the screen, never taking the keyboard or the front), over a world of fictional mail on
the fake servers, and reads like a person's account of what they did:

```python
from mmtest import mail

def test_a_reply_answers_the_sender_and_threads(world, app):
    note = world.deliver(mail.from_("lin").subject("Lunch on Friday?"))
    app.inbox.show_tab("Everything")
    app.inbox.row(subject="Lunch on Friday?").open()
    app.reader.reply().type("See you there.")
    app.composer.send()
    world.clock.advance(seconds=11)                 # past Undo Send's window
    assert world.smtp.wait_for_one().message["In-Reply-To"] == note.message_id
```

```bash
just e2e                                         # every scenario, four processes at a time (builds mm-served first)
just e2e --client mac                            # only on MailMind Dev, built once into shells/apple/build if it changed
just e2e -m compose                              # one feature: the folder's name under tests/scenarios
just e2e tests/scenarios/compose/test_reply.py --keep   # a failure stays up for `just mm attach` until `just mm down`
just e2e catalogue                               # and write build/catalogue.md: each scenario's sentence and steps
```

- **Where.** Scenarios are `tests/scenarios/<feature>/test_*.py`, named as sentences; the framework is
  `tests/framework/mmtest/` (`world.py`, `page.py`, `mac.py`, `shown.py`, `screens.py`, `trace.py`, `plugin.py`),
  loaded by `tests/conftest.py`. They are marked `scenario` and skipped unless pytest runs with `--e2e`. A scenario runs
  on the page unless it says `@clients("page", "mac")` (or `pytestmark = clients(...)` for a file); a bug on one client
  is `@known_bug("mac", why)`, the scenario stating the right behaviour.
- **The world** is a temp home with a copy of the corpus's database, the fake IMAP, SMTP and Claude servers, and the
  server on it. Its clock stands at `conftest.NOW` and moves only by `world.clock.advance(...)`, which moves the
  server's and the page's together. Background jobs are paused: `world.run("outbox")` pumps one, and `world.smtp.wait_for_one()`
  pumps the outbox. `world.judge(note, importance=5)` stands in for the AI's triage, `world.first_run()` for a person
  the guide hasn't been offered to.
- **Each action settles** before the next line: the page has applied the core's last event, nothing is in flight, no
  short delay or animation is pending, and the jobs the app kicked have run. A step that can't settle fails saying what
  was busy. Don't wait or sleep in a scenario.
- **What a person sees** is `app.shown()`, a text snapshot (its `text()` is what `mm shown` prints), with `rows`,
  `chosen`, `open`, `composer`, `floats`, `toast`, `tray`, `focus` and `count(tab)`. Assert on it, or on the world
  (`world.where(subject)`, `world.smtp.sent`), never on the page's DOM.
- **Finding things** is by role and label within a region (`app.find("button", "Reply", within="reader")`). The few
  anchors are `data-mm` attributes on the page and `.accessibilityIdentifier`s in the Mac app, listed in
  `tests/framework/anchors.toml`; `tests/unit/test_anchors.py` holds both to that list. Add one only where role and label can't work, and list it there.
- **The oracle** runs after every step (`mmtest/oracle.py`): something visible has the keyboard, words typed into a
  composer's body are kept (on screen, a draft, the outbox or sent), and the open message is among its folder's rows
  or the reader says where it is. `Truth` is read from the world's database, read only. A step that breaks one fails
  with both readings; a step that is about a lag on purpose says so first (`app.relax(name, why)`), and a scenario that
  throws its words away says that (`trace.discarded()`).
- **A failure** prints a one-line repro (`just e2e <test> --client page`), what was shown when it failed, and every
  step; `build/traces/<test>/` keeps `trace.txt`, `trace.jsonl`, `shown.txt`, `picture.png` and `server.log`. The run
  ends with its slowest steps. The page's own problems (an uncaught error, a console error, a request off its origin)
  and the server's tripwire fail a scenario too.

`mm` is the same framework by hand, on a world of its own in a temp home, under the same tripwire:

```bash
just mm up page          # a world and the page on it, then an `mm>` prompt (--detach: none; --headed: see Chromium)
just mm up mac           # or MailMind Dev on it, through its driver, and the same verbs
just mm shown            # one verb at a time, as an agent drives it; `just mm help` lists them all
just mm click tab Everything in list
just mm press j
just mm shown --diff     # only what changed
just mm deliver Venue for Thursday --from lin
just mm clock +7h
just mm save-step "open the first row"   # what you did since the last save, appended to build/mm/draft_scenario.py
just mm down
```

The session is this worktree's (its socket and record are named from the worktree's path, in the system's temp
folder), so agents in other worktrees each have their own.

## The Mac app's runs

`just apple test` runs the Mac app's tests in a test bundle of their own, where no app is launched, each over a suite
of defaults of its own. `just apple demo`, its `smoke`, `measure` and `picture`, `just apple smoke` and `measure`, the
release check and CI's `mac-floor` launch the app itself, and every build of it is `io.github.lanterno.mailmind`, the
person's own MailMind's identifier, whose defaults macOS would hand it. So a run that isn't a person's (one that names
a home with `MAILMIND_HOME`, the keychain's stand-in with `MAILMIND_TEST_KEYCHAIN`, or a measure mode with
`MAILMIND_MEASURE`) keeps its preferences apart by itself, however it was started: the first thing it does
(`Sources/main.swift`, `RunPreferences`) makes its user defaults volatile, so it reads and writes nothing of the
person's MailMind (its settings, the read-only switch, the window frames AppKit saves, a window's saved state). It
carries in the Mac's own settings (Dark Mode, language and region), and keeps its own in its home, as
`Library/Preferences/io.github.lanterno.mailmind.plist`; one that names no home keeps them only while it runs.
`demo_home.py` checks after each run that the file is there (`tests/unit/test_mac_demo_home.py`).

To open the app by path, as an agent might, name a temp home, the keychain's stand-in in it and a `MAILMIND_DB_KEY` of
the run's own, and read the run's preferences in that home, never with `defaults` on the app's domain, which is the
person's. `CFFIXED_USER_HOME` is no help: on macOS 26 it moves the home folder, but not the defaults.

## Supply chain

`just audit` (part of `just verify`) looks up what the lockfiles pin: `pip-audit` for `uv.lock`, and `osv-scanner` for
it, `web/package-lock.json`, `core/Cargo.lock` and the web and desktop shells' lockfiles.
A finding fails it. With no network it says so and passes. `web/osv-scanner.toml` holds what it may pass over, each with its reason and a date it lapses on.
