# The bounded contexts

See [Architecture](architecture.md) for the layers around them.

- `mm-assistant` is the first bounded context: what MailMind asks Claude, or the provider chosen instead (see [AI calls](ai.md)).
  Its use cases and its rules are modules of the crate (`core/crates/mm-assistant/src`), which depends on `mm-kernel`
  and on no other context's crate. `ports` and `background_ports` hold the ports, `gateway` the `Gateway` and `governor`
  the `CostGovernor`. The use cases are `calls` (`Calls`, the way every call goes), `status` (`Status`, how AI stands,
  and each call's outcome), `assessments` (`Assessments`, a message's verdict and the assess job's round,
  `Assessments::round`) with `batches` (`Batching`, its batches), `context` (`Context`, what the model reads of a
  conversation: the first message and the last 19, trimmed and within the caps, with a missing body asked of the
  `Mail` port, `Mail::fetch_text`, which the Mailbox's body fetch answers at interactive priority), `thread_digest`
  (`ThreadDigest`), `briefs` (`Briefs`), `reviews` (`Reviews`), `reply_draft` (`ReplyDrafts`), `rewrite`
  (`rewrite::rewrite`, a function over `Calls`), `ask` (`Asker`), `asking` (`Asking`, what a request asks of the
  briefs and the reviews), `prepared_replies` (`PreparedReplies`, drafting ahead), `extract` (`Extractor`, what a
  message proposes for a calendar or a to-do list, on a person's click) and `bulk` (`BulkCommands`, a command in words,
  planned and frozen; `BulkCommands::take` hands a plan over once, and its confirm is one of the contract's commands,
  `mm_server::commands`). The rules, with no I/O, are `models` and `features` (what it knows about the models and the
  features), `prompts` (the book of what the model is told), `prepared_reply` (a reply drafted ahead's rules: its key,
  what's eligible, when one may be served, the backoff and the three strikes, `Breaker`; `Answers::reply_worthy` gates
  what is spent, not what is served), `brief`, `review` and `digest` (what is taken from a model's answer, within its
  caps, and in `brief::fallback` and `review::fallback` what stands in when it won't do), `ask::cited` (only the ids the
  model was shown) and `action_plan` (what is taken from a plan, and how far a verb may reach). The `LanguageModel`s are
  crates of their own on `mm-net`: `mm_claude::ClaudeApi` (the Claude API's Messages endpoint and its Message Batches)
  and `mm_openai::ChatApi` (every other provider, over OpenAI's Chat Completions). With AI off there is no model:
  `InForce::lm` holds why (`providers::Off`), and a call is `NotSent::AiOff` before anything is sent.
  `mm-store/src/assistant.rs` keeps what the AI said (the `Answers` port) and the usage ledger,
  `mm-store/src/assistant_background.rs` what triage and drafting ahead read and keep, and
  `mm-store/src/assistant_batches.rs` the batches. `providers` says what each provider is and why AI is off, the
  `Engine` port which is in force (`Engine::in_force`), and `catalog` (`Catalog`) lists a provider's models for
  Settings. `mm-server/src/assistant_wiring.rs` binds them (`Assistant::assemble`), resolves the key (`ApiEngine`), and
  is how the routes and the other contexts' wiring reach the Assistant: `app.assistant.calls`, `.status`, `.governor`,
  `.digest`, `.extractor`, `.drafting`, `.asker`, `.asking`, `.bulk`, `.catalog` and the rest of `Assistant`'s fields.
  `Context`, `Briefs`, `Reviews` and `ReplyDrafts` are no fields of it: the use cases that read through them hold them.
  `mm-server/src/background.rs` (`Background`, `app.background`) holds `Assessments` and runs the rounds.
  The mail it reads goes through its `Mail` port (`AssistantMail`) and a bulk command's filter through `PlanSearch`
  (`Planning`), both bound there.
- `mm-accounts` is the second: the mail accounts and how MailMind reaches each. `App::assemble` (`mm-server/src/app.rs`)
  binds it, and a route reaches it there: `app.directory` (the `Directory` of the file), `app.connections`, `app.health`,
  `app.presets` and `app.logins`. The other contexts' wiring (`sync_wiring`, `command_wiring`, `compose_wiring`,
  `idle_wiring`, `kept_wiring`) reads an account with `Directory::get` and `Directory::accounts`, and logs it in through
  `login_wiring::ImapLogin`.
  `mm_accounts::ports` holds `ConfigFile`, `OnePassword`, `Variables`, `SyncRecord`, `LoginProbe`, `AccountMail`,
  `AccountEvents` and `MailHosts`; the Keychain is the kernel's seam (`mm_kernel::seams::Keychain`), which
  `mm-server/src/login_keychain.rs` implements through `/usr/bin/security`. `mm-store/src/config.rs` is the first port's
  adapter, which `directory::Directory` reads and writes `mailmind.config.json` through. Its `read` parses the file again
  only when its inode, size or modification time changed, and hands each caller a copy of its own; `write` replaces it
  atomically, readable by its owner only. `one_password::OpReads` keeps an `op` read for the process, and
  `keychain_reads::KeychainReads` an API key's Keychain item (once for each version the file names), each only when it
  succeeds; `mm-server/src/one_password.rs` (`OpCli`) is the program behind the first. `Directory` keeps a secret in
  the login Keychain or takes one out (`keep`, `discard`), forgetting what was read of the item before and after.
  `credential::CredentialRef` is the one reader of the styles the file allows (`keychain`, `op`, `env`, the Bridge
  password). The file never holds a secret itself: a `{"plain": ...}` or a bare string reads as `Style::Plain` only to
  be refused, and so does a password under a key of the entry's own (`credential::PASSWORD_KEYS`). No login reads it
  (`Directory::password` answers `PlaintextSecret`), so the account says it has no password (`NO_PASSWORD`) and a test
  of it says a password written in the file is never used and to type it in Settings, which keeps it in the Keychain
  and takes it out of the file; an API key held that way reads as no key; and no
  request can write one (`credential::credential_from`). A password typed into Settings is `credential::Asked::Typed`,
  which no file can hold, until `Directory` keeps it in the account's own item, `account:<address>`
  (`credential::account_item`), and writes `{"keychain": item, "version": n}`: a new one replaces what the item held and
  is the next version (`credential::keychain_credential`), so IDLE logs in afresh; `Directory::password` asks the
  Keychain for an account's item as each login needs it. Removing the account takes its item out, and a Keychain that
  won't is `Unreachable`, the file left as it was. A draft's test tries a typed password and keeps it nowhere. Each AI
  provider's key and the Proton Bridge's password are kept and taken out from Settings through `/api/ai/key` and
  `/api/accounts/bridge-password`
  (`mm-server/src/routes/keychain.rs`; `Directory::set_api_key`, `clear_api_key`, `api_keys_kept`,
  `set_bridge_password`, `clear_bridge_password`), in `<provider>-api-key` and `proton-bridge-password`; AI's switch,
  provider, model and URL are preferences, held to their sets and limits in `mm_accounts::preferences`; the Bridge's
  password is the first of what the environment gives, 1Password's item when the environment names one, and the
  Keychain's item (`mm_accounts::bridge`), kept for the process once found, and a new one tells each account on the
  Bridge it changed (`Connections::set_bridge_password`).
  `App::assemble` gives `Directory` and the Assistant's key (`assistant_wiring::ApiEngine`) one `OpReads` and one
  `KeychainReads`: the key is read through both, and `Directory` forgets what was read as it keeps or replaces a
  secret. `LoginProbe` is bound in `mm-server` (`account_wiring::ServerProbe`), and is no adapter of Accounts': a login
  goes through `login_wiring::ImapLogin`, on `mm-imap`, and the outgoing server's through `mm-smtp`.
  A Gmail App Password typed as Google shows it, four groups of four letters, is kept and tried without its spaces
  (`account::as_kept`), and a test of a login Gmail refused says in `connections::quiet_for`'s words which refusal it
  was and what to do. `presets::Presets` answers `/api/accounts/preset`: a provider's preset (`presets::PROVIDERS`:
  Gmail, iCloud, Yahoo, AOL, Fastmail, Microsoft and Proton, each with its settings, its note and the page where its app
  password is made) for its own domains, and offered for a domain whose MX records name its servers, which
  `mm-server/src/mail_hosts.rs` asks of the nameservers `/etc/resolv.conf` lists, through the `MailHosts` port (one
  question over UDP, `mm_net::dns`). Microsoft's two (its own domains', and an organisation's by its MX records) take no
  password: `Provider::sign_in` says who to sign in with, and the answer has settings only where this app is registered
  there (`Presets::signing_in`, [microsoft.md](microsoft.md)). Signed in, `Connections::signed_in` tries the token at
  the incoming server and then the outgoing one, and saves the account as `{"signed_in": "microsoft"}`: one whose
  mailbox refused isn't saved, and one whose outgoing server did is, with what to do about it. iCloud's has no settings
  for an iCloud+ custom domain (`presets::Provider`'s `custom_domain`): iCloud lets other mail apps sign in only with the
  @icloud.com address, and an account logs in with the address typed, so the form says to add that one instead. A test
  of a login (`Connections::test`) logs in at the outgoing (SMTP) server too, once the incoming one let it in, and a
  failure says in `login_words::said_of`'s words what went wrong and what to do next, with the page that helps, by the
  class `connections::quiet` named, which stays in the answer's `error`. A Proton account logs in with the Bridge's
  password, which only a saved account is tested with (`mm_accounts::draft`), so the forms test a new one once it is
  added. Removing an account with `delete_mail` lets go of what this Mac keeps of its mail too: `Connections::delete`
  asks the `AccountMail` port, and `mm-store/src/account_mail.rs` lets go of each context's rows under the address in
  one write, with Undo's entries, the audit trails' records, the Curation's ways out of a list and the AI's cards, on
  the account's gate (`account_wiring::KeptMail`, which waits thirty seconds for a gate that is held and then goes
  anyway). `AccountChange::Removed` is published first: it stops each of the account's syncs in flight at its next
  message (`mm_mailbox::flights`), and the forget runs again as the last of them lands, so nothing a sync read after it
  stays. A read of a first scan's older mail is a flight too. Nor is anything kept of how the account's syncs went
  (`Syncing::removed`): its status, how far its first scan had got and its run of failures go now, and again as the
  last flight lands, so the account added again starts its health afresh. The open tabs then hear `reconcile` with the
  account and `pruned`, how many copies went (`mm-server/src/routes/accounts.rs`).
  An account is a struct, `account::Account`, which `Account::from_entry` fills in from the entry the file holds; the
  entry itself stays JSON as it parsed. `account::Endpoint` (`imap_endpoint`, `smtp_endpoint`) works out a server's
  host, port and TLS from an entry and its type, and an SMTP host left out is the IMAP host, so an account with one
  endpoint has both. `Directory::add_account` refuses an address already there. Both it and `update_account` refuse a
  credential no login could read, and an endpoint no connection could reach, the last only for what the write changes
  (`account::refuse_bad_endpoints`): what the file already held is the owner's, and an entry is read however it stands.
  `account::validate_new` still judges a whole entry: an edit of one with an unknown type, a port out of range or a
  generic account's host gone says so. `mm_accounts::draft` says what an unsaved account may try (see
  [Security model](security.md)).
  What an account's server does on its own is said where it is needed, each from the account's type: Gmail archives
  by dropping `\Inbox` (`mm_mailbox::destination::Provider`), threads by X-GM-THRID (`gmail_threads`, which
  `sync_wiring::DirectoryAccounts` sets) and files sent mail itself (`saves_sent`, which
  `compose_wiring::SendingAccounts` sets); Proton marks trashed mail read (`Provider`'s `marks_trash_read`); and Proton
  Bridge's connection (or any loopback STARTTLS server's) is recycled sooner in the keeper (`kept_wiring::keeping_of`,
  `mm_mailbox::kept::Keeping::BRIDGE`). No server is sent a bulk `EXPUNGE`, and one moves mail by what its
  CAPABILITY says (`session::offers_move`). `mm_accounts::health` says how an account
  stands: `Health` answers `/api/account-health` from what its syncs came to, and `healthy` says whether it is well. The
  Mailbox reports through the `SyncRecord` port (`wiring::MailboxSyncs`), and it names what kind of trouble an error is,
  from its class and never its text (`mm_mailbox::syncing::error_kind`). A failure that may pass
  (`mm_mailbox::sync_health::may_pass`: a connection lost, refused or too slow, a name not found, a login its server
  couldn't take for now) shows only once the account's next sync fails too, or three minutes on, and its record keeps no
  error until then, and a wake from sleep starts such a run afresh (`Syncing::woke`); a refusal shows at once, and so
  does a certificate no trusted root vouches for. `ports::AccountChange` holds `Added`, `Changed` and `Removed`, which
  `Connections::add`, `edit` and `delete` publish through the `AccountEvents` port once the file holds the change (a
  refused change publishes nothing), and `CredentialsRejected`, which `ImapLogin::try_login` publishes when a server
  says no to a login. `heard::AccountsHeard` hears each first, then IDLE's workers (`idle_wiring::IdleHeard`) and the
  account's kept connection (`kept_wiring::KeptHeard`). `logins::Logins` is told of a refusal and holds that login back
  (`mm_accounts::login_hold`): five minutes, twice that for each refusal after a hold ended, up to an hour, since a
  server counts them and everything the app does opens a connection of its own. `ImapLogin::open` asks first and fails
  as the refusal did (`LoginRefused`) with nothing sent, so the sync, IDLE's workers, the change queue, reconcile and a
  click all do as they did on the refusal, and health reads the same. A connection lost during LOGIN and
  `[UNAVAILABLE]` are no refusal (`login_hold::refuses`). A hold names the server, address and credential together
  (`login_hold::login_id`), so another of any of them isn't held, a file edited by hand included. `Changed`, `Removed`,
  a login that works and the page's Retry (`/api/sync-retry-account`, `Logins::forget`) end it, and Test goes whatever
  it says (`ImapLogin::try_login`); a draft (`ImapLogin::session_for`) neither asks nor tells. It is process state, so
  a restart ends it. SMTP has its own: a refused AUTH is a 5xx (`mm_smtp::Error::permanent`), and the outbox gives up on
  its first try.
  `mm_accounts::tls_pin` says how a loopback certificate is pinned, and `is_loopback` is the one list of hosts whose
  certificate checks a mail connection may skip (the `loopback` of `mm_imap::Endpoint` and `mm_smtp::Endpoint`; see
  [Security model](security.md)). The crate depends on `mm-kernel`, `serde_json` and `sha2` alone, and reads neither
  the disk, the network nor the clock.
- `mm-mailbox` is the third: the mail on each server and its folders. `roles` says which folder plays which role
  (`inbox`, `sent`, `drafts`, `archive`, `all`, `junk`, `trash`, else `custom`): INBOX by name, then the SPECIAL-USE
  attribute, then the whole last segment of the name, never part of one ("Bulk orders" is nobody's junk). Where
  several could play a role, an attribute beats a name, a shallower path a deeper one, then the lower name, never
  LIST's order (Proton Bridge shuffles it). `mm_imap::parse_list` reads a LIST answer into `roles::Folder`s, literals
  included.
  An account's Trash is found, not assumed: `roles::trash(folders, named)` is the folder the account names where the
  server lists it, else the folder `find` gives the `trash` role, else the name, and `session::find_trash` asks a live
  session, for a delete as it is tried and for a sweep's and an expiry's round.
  `session::find_role(server, wanted)` finds a folder on a live session; the rail gives each role to the one folder
  `find` picks (`roles::playing`), and `all` (Gmail's All Mail) is where archiving goes only when there is no
  `archive`. The port for one logged-in connection is two traits. `ports::MailSession` is what the rail asks: the
  folders LIST names, a folder's STATUS and `logout`. `session::MailServer` extends it with the rest: its capabilities
  (what the server says after login), `enable_condstore` (before any select, or the folder says no `highest_modseq`),
  select, UID search (`session::Search`, what changed since a modseq and a message by Message-ID among its forms),
  headers (in batches of `HEADER_BATCH`, with Gmail's thread id and its labels when asked), the arrival date
  (`arrivals`), flags, a body, several messages' openings or bodies in a FETCH, flag and Gmail label changes, copy,
  move (`uid_move`), a UID expunge of the UIDs named, append (the new UID when the server says it), a folder made,
  renamed or deleted, and NOOP. IDLE is a third, `realtime_ports::IdleSession`: `idle`, and an `interrupter` that ends
  the wait from another thread. Names are as LIST gave them, and an error is a Rust value that holds a class, never
  what a server said: from a `MailServer` a refusal is `ServerError::Refused` and a lost connection
  `ServerError::Unreachable`, the rail's trait answers `ports::SessionError`, and `mm_imap::Error` turns into either.
  `session::move_by_copy` is the move a server without MOVE gets.
  The rules with no I/O are modules beside them: `sync_plan` (what a sync of one folder asks for, and a server's flags
  as columns, `COLUMNS` and `columns_of`; a read of them writes nothing over a row a queued change still owes the
  server), `reconcile`'s `renumbered` and `empty_search` (what a reconcile may not take away), `command` (a change as
  its row says it, and the copy of a message it is of, `ServerCopy`), `listing` (how a stored row is read for a list)
  and `inline_images`. What a message's headers come to as it is stored is `mm_content::mime::fields`.
  `destination` says where a filing goes, asked of the server at each try (`resolve`), as a value: the folder, or
  Gmail's `\Inbox` label to drop, and whether the server marks read what lands there, by what the account's provider
  does (`destination::Provider`). A MOVE goes where the server offers one (`session::offers_move`), and a COPY,
  checked, before the original goes where it doesn't: `server_ops` for a command, `session::move_to` for what a sweep,
  a folder's delete and a reversal ask. Neither sends a bulk EXPUNGE, on any server: `MailServer::expunge` is a UID
  EXPUNGE of the UIDs it is given, and `mm-imap` sends that or, given none, nothing.
  The one IMAP adapter is the crate `mm-imap`, on `mm-net`: `Server::connect` opens the connection and starts TLS,
  with the server's certificate in hand before anything is sent, `Server::login` gives a `Session`, and `Session`
  implements `MailSession`, `MailServer` and `IdleSession`, its answers read by `imap-proto` (`codec`), which only this
  crate depends on. In a command a folder name goes only through `mailbox_arg` (`mm-imap/src/list.rs`) and any other
  quoted value through `imap_quote` (`mm-imap/src/names.rs`), where `gmail_labels` is the one form Gmail's labels are
  sent in; a value none of them can carry is refused and never sent. LOGIN quotes its own two, having refused a line
  break or a NUL in either.
  The SQL is `mm-store`, which implements the crate's storage ports on `Database`: `mailbox.rs` and `mailbox/`
  (`lists`, `bodies`, `digest`) what is read of the stored mail, `mailbox_sync.rs` what a sync writes,
  `mailbox_commands.rs` the command log's rows, the queue over them and the undo stack, and beside them
  `mailbox_folders.rs`, `mailbox_backfill.rs`, `mailbox_forget.rs`, `mailbox_tidy.rs`, `mailbox_image_senders.rs`,
  `labels.rs`, `sync_state.rs` and `copies.rs` (the row a key, folder and uid name now). `mailbox_sync.rs`
  asks `threading::Threader` for thread ids. No other context crate depends on `mm-mailbox`: what one needs of the
  Mailbox is a trait in its own ports, which `mm-server` implements over the Mailbox's use cases (`CurationFiling` and
  `FilingFlags` in `filing_wiring.rs` over `Filing`, a sweep's live session in `cleanup_wiring.rs` over `MailServers`,
  `MailboxSyncs` in `wiring.rs` over `sync_record::SyncRecords`).
  `ImapLogin` (`mm-server/src/login_wiring.rs`) opens every IMAP session the app does (`ImapLogin::open`): TLS, a
  loopback server's certificate checked against its pin before the password is read or sent, the login, and a login
  its server refused not at all until its hold ends (`mm_accounts::logins`, above). `ImapIdle` (`idle_wiring.rs`) hands
  them to IDLE's workers and `ImapServers` (`sync_wiring.rs`) to everything else. In a read-only process `ImapServers` hands each inside `session::ReadOnly`, which opens every folder read-only
  and refuses a write before it is sent.
  `mm-imap/src/commands/tests.rs` and `idle/tests.rs` run the session against a scripted server that misbehaves,
  `codec/tests.rs`, `session/tests.rs` and `wire/tests.rs` hold what it reads, `mm-imap/tests/imap.rs` LIST's answer,
  a folder name as an argument and what a connection refuses before any credential could go,
  `mm-imap/tests/quoting.rs` hostile names and values through `mailbox_arg`, `imap_quote` and `gmail_labels`,
  `mm-server/tests/imap_asks.rs` a session against a stand-in server on loopback, and `mm-mailbox/tests/session.rs`
  what the use cases build on the port.
  The use cases are `commands` (`MailCommands`, the one path a change to the mail on a server takes), `server_ops`
  (`ServerOps`, what a try asks of the server, and the reversals), `ingest` (`Ingest`, mail into the database),
  `syncing` (`Syncing`, each account's sync), `backfill` (`Backfill`, the body backfill), `reconcile` (`Reconciler`,
  what the server no longer holds, and the record of each account it pruned, which `command_ports::Tx::audit` writes
  in a write block of the Reconciler's own, after the server and before the next turn asks it anything), `folders`
  (`Folders`, the rail), `opening` (`FolderOpening`, a folder's sync as it opens), `lists` (`Lists`, what the page
  lists), `bodies` (`Bodies`, a message opened), `image_senders` (`ImageSenders`, the senders a person said to always
  show images from: the `image_senders` document, a sorted list of addresses in lowercase, through
  `mm_store::mailbox_image_senders::ImageSendersDocument`; `image_senders::address_of` says what names one, and a
  message opened says `images_allowed` of its own sender, its body still holding images back until the reader asks),
  `filing` (`Filing`, a person's filing, and the tray), `folder_changes` (`FolderChanges`, a folder made, renamed or
  deleted on the server, by the rules of `folder_change`), `reversal` (`Reversals`, what reverses a move), `stats`
  (`LiveStats`), `kept` (`KeptServers`, each account's connection kept between the jobs that hold its gate and lent to
  one at a time), `warm` (`Warming`) and `realtime` (`Realtime`, IDLE's workers, kept in line by `idle_supervisor`),
  and `sync_ports::MailboxEvent` the events they publish through the `sync_ports::Events` port, which `Heard` in
  `mm-server/src/heard.rs` hears. `App::assemble` binds them, and a route reaches each through a field of `App`:
  `commands` (whose `ServerOps` is `MailCommands::server`), `ingest`, `syncing`, `backfill`, `reconciler`, `folders`,
  `reading.lists`, `reading.bodies`, `image_senders`, `filing`, `folder_changes`, `undo`, `stats`, `kept`, `warming`
  and `realtime`. A snooze, a mute and a block are reversed by their own contexts (`Snoozing::reverse`,
  `Muting::reverse`, `Screener::reverse_block`), and `undo::Undo` is handed each kind's reverser there: `Reversals`,
  and `SnoozeReverser`, `MuteReverser` and `UnblockReverser` from `filing_wiring.rs`. Beside the standard library the
  crate depends on `mm-kernel` and `mm-content`, and on `regex`, `serde_json` and `sha1`.
- `mm-discovery` is the fourth: finding mail by what a person types. `query` holds `QuerySpec`, the search grammar
  parsed, by a parser no input can make fail (`QuerySpec::parse`). `narrows()` is what a bulk command must pass: a
  folder or an account alone spans nearly everything, and a negation never narrows by itself. The crate also holds
  `guard` (`sweeps_whole_mailbox`: a filter resolving to 60% of all mail, `BROAD_FRACTION`, is a sweep of the whole
  mailbox), `search` (what a search asks around its `QuerySpec`, its results in order, one a message, and each read by its place),
  `views` (what makes one and which may go), `documents` (what the hub asks, counts as one file and shows), `known`
  (what is asked after, in which forms, who the stored mail vouches for given the facts, and how the answer reads),
  `contacts` (autocomplete's needle and the card), `suggest` (what the search box offers as you type), `senders` (what
  is said of a sender as a message opens) and `arrival` (`refusal`: whether a query can be judged of mail as it
  arrives). None of them reads a clock: a use case is handed `mm_kernel::seams::Clock` and the person's
  `mm_kernel::zone::Zone`, and passes the time on. The use cases are in the same modules: `Search`, `SavedViews`
  (`SavedViews::post` reads, changes and writes the views in one write block, through `ViewsStore::change`, so two
  saves at once lose neither), `DocumentHub`, `Contacts`, `KnownContacts`, `Suggesting` and `SenderFacts`, and what
  they need of the world is in `ports.rs`. `mm-store/src/discovery.rs` answers most of it: `to_sql` turns a parsed
  query into a MATCH and bound SQL, `fits` says whether one stored message is one a query finds, and `DiscoveryStore`
  reads `messages` and the rest as read models and writes nothing but the saved views, the `views` document in the
  database. `mm-store/src/documents.rs` reads the attachments. The
  index itself is kept up to date where the Mailbox's rows are written (`index_message` and `delete_message` in
  `mm-store/src/mailbox_sync.rs`). `Discovery` in `mm-server/src/bound.rs` binds the use cases, and it's how the
  routes in `mm-server/src/routes/discovery.rs` reach them (`app.discovery.known.ask(...)`) and `mm_server::views` a
  search's order and rows (`app.discovery.search.order(&asked)`); the Document Hub and the sender's facts are bound in `mm-server/src/reading.rs`
  (`app.reading.documents.page(&want)`). A folder's role goes through the `FolderRoles` port, which `ListedRoles`
  answers from what the account's last LIST said (the Mailbox's `Folders::role_as_listed`, its SPECIAL-USE attribute
  first, else `mm_mailbox::roles::role_by_name`), and the account list through `AccountNames`, which
  `KnownAccounts` answers from Accounts' `Directory`. What Curation's filters ask of Discovery is bound there too
  (`ArrivalConditions`, and `StoredConditions` in `mm-server/src/arrival_wiring.rs`). The crate depends on `mm-kernel`
  and `serde_json` alone.
- `mm-curation` is the fifth: what stays in your inbox. It holds `classifier`, `rules` (`RuleSets`, the four sets as
  the classifier reads them, and what a domain rule covers, `domain_covers` and `domain_listed`, for the classifier,
  the Screener and expiry), `rulebook` (`Rules`, the rule book as its document holds it: what a token is, what a rule
  may name and who is left to decide on), `cleaning` (`Plan`: who it blocks, how far its sweep goes, reading one past
  the cap to know it was hit, `within_cap`, and what its moves came to, `tally`), `sweep_plan` (how an inbox falls and
  how a stored row is judged), `sweeping` (`Read`, a message as a sweep reads it), `expiry`, `cleanup` (the noise
  score, its bar and the order) and `unsubscribe` (`Attempt`, what each way out comes to and what is latched; what a
  mailto may send and what a preview shows). What goes to the server, in what order, is the use cases': audit before a
  move (`Sweeps`, `Expiry`), block before sweep before unsubscribe (`Cleaning::execute`). A rule change's `reclassify`
  (`screener::reclassify`) is a direct call: its count is in the answer (`Screener::rule`), it runs after the sweep,
  and when it fails an Undo of a block says so (`Screener::reverse_block`). The use cases are `Cleanup` (who to clean
  up after first), `Cleaning`, `Unsubscribing`, `Screener`, `Sweeps`, `StoredPlans`, `Expiry`, `Filters` (a search
  that stars or marks read new Inbox mail), `Arriving` (those filters judged of a message as it arrives) and `Audit`,
  and what they need of the world is in `ports.rs`, `cleanup_ports.rs` and `arrival_ports.rs`. In `mm-store`,
  `curation.rs` holds `CurationStore`: the rule book, the `rules` document in the database, changed in one write block
  (`RuleBook::change`), and stored mail by sender; `curation_inbox.rs` reads each stored inbox for a sweep's plan; and `curation_cleanup.rs` reads
  `messages` as a read model, owns `unsub_log` and `sender_unsub`, and is the `SweepTrail` port: a record of each
  message a sweep or expiry trashes (`swept`) and of each sender's cleanup (`cleaned_up`), rows of `audit_events`.
  `Audit::read` reads every trail as one for `/api/audit` (`AuditTrail::newest`). `mm-oneclick` is the one-click POST
  (`OneClick`), the one request MailMind makes to an address a message named, vetted as hostile. `Curation` in
  `mm-server/src/bound.rs` binds the Screener, the filters, the audit trail and the candidates, and `Cleanups` in
  `mm-server/src/cleanup_wiring.rs` a sender's cleanup, a sweep and expiry, and they are how the routes in
  `mm-server/src/routes/curation.rs` and `mm-server/src/routes/cleanup.rs` reach Curation
  (`app.cleanups.cleaning.execute(&asked)`, `app.cleanups.sweeps.run(...)`). Filing goes through the Mailbox: the
  `ports::Filing` port is `CurationFiling` in `mm-server/src/filing_wiring.rs`, over `mm_mailbox::filing::Filing`. A
  message's rows are the Mailbox's: Curation's store writes of one only how it is classified and the way out its
  headers name, and a row a sweep or expiry moved goes through the Mailbox's `delete_message`. The secret a cleanup's
  confirm tokens are signed with is this run's CSRF token, from the perimeter (`perimeter::new_token`), which
  `App::assemble` hands to `RunTokens`. A sweep's `move_verified` is `sweeping::move_verified`, which expiry calls
  too, over the `LiveSession` port that `ServerSession` in `cleanup_wiring.rs` answers on one of the Mailbox's
  sessions. The crate depends on `mm-kernel` and `mm-content`, with `regex` and `serde_json`.
- `mm-attention` is what asks for you later: snooze, mute, reply later and follow-ups. It holds `snoozing` (a wake
  time from a preset or a date within its window, `wake_time` and `in_window`, and what Undo gives back,
  `restorations`), `muting` (a repeat does nothing, and what Undo gives back), `events`,
  `threads` (the conversation each row named is in) and `followups`: how long a thread may wait (`GRACE_DAYS`, `EXPIRE_DAYS`),
  and what a pin, a dismissal and an un-pin make of a follow-up (`pinned`, `dismissed`, `unpinned`: a person is done
  with the conversation as it stands, so nothing waits on it until more comes in it or they write there). What a send
  makes of one is said where Compose's sends are bound (`followup_sent` in `mm-server/src/compose_wiring.rs`). The
  every-minute round asks its questions of every thread inside one write, so it runs in SQL, and its conditions are
  stated there and nowhere else: `mm-store/src/attention.rs` builds each statement condition by condition, in the
  order `AttentionBook::follow_up_round` runs them: `resolve_sql` (what meets a commitment), `EXPIRE` (a received
  nudge that has nagged long enough), `promote_sql` (a sent one comes due) and `detect_sql` (a received nudge), taking
  the days from `followups`. The end of a sync asks `resolve_sql` too (`resolve_followups` of
  `mm-store/src/mailbox_sync.rs`). A dismissal stays through every round. A mute leaves a follow-up as it is: which ones
  a person waits by is one condition (`awaited`, in `mm-store/src/conditions.rs`), which the lists, their counts, the
  brief's card and the week's review share, and it leaves out a muted conversation's, so what was put aside is there
  again once that is unmuted. `mm-store/src/attention.rs` holds the SQL of `snoozes`, `muted`, `tasks` and `followups`
  (`AttentionStore`), and for a pin or a dismissal reads the follow-up, asks the crate and writes what it says
  (`AttentionBook::follow_ups`). The use cases are `Snoozing`, `Muting`, `FollowUps`, `Tasks` (what
  a person confirmed from their mail, kept by message key and never by pk) and `followups::clocked_round`, the
  every-minute job, and what they need of the world is in `ports.rs`. They say what happened once it has committed,
  through the `Events` port (`AttentionEvent`: `SnoozesChanged`, `MutesChanged`, `FollowUpsChanged` and the like), and
  `Heard` in `mm-server/src/heard.rs` does what that makes stale and tells the tabs. `Attention` in
  `mm-server/src/bound.rs` binds them, and it's how `mm_server::commands` snoozes, mutes and puts aside (`app.attention.muting.mute(...)`) and
  the routes in `mm-server/src/routes/attention.rs` answer the rest (`app.attention.follow_ups.waiting_on_others()`). A message's row is read, and a
  flag change queued for its server, in the `AttentionBook` block that decided it, and the `Flags` port (`FilingFlags`
  in `mm-server/src/filing_wiring.rs`) tells the Mailbox's filing. A snooze's undo entry goes on the stack in the
  block that hides its mail (`AttentionBook::snooze`'s `SnoozeUndo`), and a mute's in the block that mutes
  (`AttentionBook::mute`'s `MuteUndo`), so both land or neither, and the Mailbox's `mm_mailbox::undo::Undo` is handed `SnoozeReverser` and
  `MuteReverser`, which call `Snoozing::reverse` and `Muting::reverse`. `mm_kernel::verdict` is a different module,
  what a verdict asks of you. The crate depends on `mm-kernel` and `serde_json` alone.
- `mm-calendar` is the sixth: invites, recurring series, Today & next and RSVP replies. Its rules are `invite` (what the
  reader finds in an event, `Fields`, and what that comes to, `Invite`, the card's words included), `agenda`
  (which event a message speaks for, and what a cancellation or a moved occurrence does to its series), `publish` (a new
  event as a `METHOD:PUBLISH` file, which invites nobody) and `rsvp` (an iMIP REPLY, `rsvp::build_reply`, and its
  idempotency key, `rsvp::key`). The reader of an invite's text is the crate's own, behind no port: `ics` (`ics::read`,
  a text into its components), `invite::parse` (the event a card shows), `invite::events` (every event the text holds),
  `agenda::next_occurrence`, `rrule` (a rule's occurrences), `time` (`Dt`, a wall-clock time and the zone it is in, or
  none) and `windows_zones`. `ports.rs` holds the ports (`ZoneNames`, `StoredInvites`, `FolderRoles`, `Messages`,
  `SystemSend`), and the use cases are `Agenda`, `Invites`, `Publishing` and `Rsvp`, in `agenda`, `invites`, `publish`
  and `rsvp`. `mm-store/src/calendar.rs` reads stored bodies and the outbox's keys, and writes nothing; its
  `SystemZones` is the zone database, the system's zone files, each opened through `Outside`.
  `mm-server/src/calendar_wiring.rs` binds them (`Calendar::assemble`), and it's how the routes reach Calendar
  (`app.calendar.agenda.upcoming()`, `app.calendar.rsvp.respond(&asked)`); `Invites` is bound in `App::assemble`, for the
  invite a message opens with (`MessageOpening`). An RSVP goes through Compose's outbox (the `SystemSend` port, bound to
  `ComposeSend`), and a message through the `Messages` port (`RsvpMessages`: the stored row, the account, and the body
  as the Mailbox fetches it).
  `mm-calendar` depends on `mm-kernel`, `mm-content`, `serde_json` and `sha2`, and on no calendar library. An invite is a
  stranger's text, read while a request waits, so the reader never fails or panics on one: `invite::events` holds none
  for a text that is no calendar. It takes a text of at most `invite::MAX_TEXT` characters with at most
  `invite::MAX_EVENTS`, `rrule::Rule::read` takes a rule by the day, the week, the month or the year and nothing finer,
  and each call of `agenda::next_occurrence` is given a `rrule::Budget`, a count of what its rule may look at
  (`agenda::RULE_DAYS`), since a rule that never comes to a date would walk for ever. `Agenda::soonest`, which
  `Agenda::upcoming` reads, has an allowance for one list on top (`LIST_DAYS`); a rule that spends its budget, and every
  series once the list's is spent, shows its first date (`agenda::first_date`).
  One rule says what a TZID means, `invite::zone`: a name neither the zone database nor Windows' list of zones
  (`windows_zones`) knows floats, so a VTIMEZONE counts for nothing, and `ics::read` drops each as it ends. The reader
  keeps what isn't text as its line said it (`ics::Prop`'s `raw`: a UID, an RRULE, an ORGANIZER, an ATTENDEE), since an
  RSVP echoes a UID and writes to an organizer. `Invite::to_json` holds `rdates` only where the text has some.
  `core/crates/mm-calendar/tests/reader_contract.rs` holds what the reader must do whatever the text says, and
  `core/crates/mm-calendar/tests/invite_text.rs` what a text comes to.
- `mm-compose` is the seventh: drafts, building a message, the outbox and delivery. It holds `markdown` (a body
  written in Markdown, run back through the sanitizer), `snippets`, `builder` (`build_message`, which a send, a save
  and `Outgoing::build` all build with, and `reference_chain` and `thread_ids`), `spec` (`MessageSpec`, `Built` and
  the size limits), `replies` (a reply's body and a forward's), `quote`, `composition` (what a request to send or save
  comes to: its text, its quote and the HTML that goes with it), `attachments` (a message's files, and the limits on a
  send's time, `send_after`), `draft` (what makes a save, whether one may go in and which copy is ours to remove),
  `draft_journal` (what a save records and when its push is due), `resume` (a saved draft split back into your text,
  its quote and its files, and which copy may be believed), `outbox_item` (a try's numbers, what one leaves on a row
  and what a delivered send still owes) and `events`. A row's state changes stay with the queue: they are `Book`'s
  (`sending_ports.rs`), each a conditional UPDATE in `mm-store/src/compose/book.rs` that the worker can't race
  (`outbox_claim` flips a queued row to `sending` for one caller only), so `outbox_item` holds no copy of them. The
  worker is `mm_mailbox::workers::run_forever` over its `Queue`, which `OutboxQueue` in
  `mm-server/src/outbox_worker.rs` answers from `Delivery` (`recover`, `until_due`, `due`, `send_one`). The use cases
  are `Composing` (a request made into a message), `Snippets` (a change one write block, as the saved views'),
  `Sending`, `Outgoing` (what another context sends through the outbox: an invite's answer, an unsubscribe by mail),
  `Drafting` (a save, local first and on its server after, and a draft opened back into the composer), `Drafts` (a draft
  as it opens in the reader), `Outbox` (what the tray lists) and `Delivery`, the queue and a try at one send. What
  they need of the world is in `ports.rs` and `sending_ports.rs`. `mm-smtp` is the only crate that speaks SMTP; it
  knows nothing of Compose, and `SmtpTransport` in `mm-server/src/compose_wiring.rs` binds it to the `Transport` port.
  In `mm-store`, `compose.rs` reads the outbox and the drafts for the tray and the reader and holds
  `SnippetsDocument` (the `snippets` document in the database), and `compose/book.rs` is `Book`: `outbox`, `drafts`
  and `draft_journal`, and the Mailbox's rows Compose reads, a block of work at a time. `Compose` in
  `mm-server/src/compose_wiring.rs` binds the sends, the drafts and the outbox, and it's how the routes in
  `mm-server/src/routes/compose.rs` and the other contexts' wiring reach them (`app.compose.sending.send(&asked)`,
  `app.compose.drafting.save(&asked)`, `app.compose.deliver()`, `app.compose.outgoing`); the tray and a draft
  as it opens are bound in `mm-server/src/reading.rs`, and the snippets are `app.snippets`. The copies on the server
  go through the `Copies` port, which `ImapCopies` answers on the Mailbox's sessions. A message's row goes through
  `Book`, and what's kept about folders through the `Screen` port (`ComposeScreen`, over the Mailbox's `Folders`). What
  Compose says happened (`ComposeEvent`: `Sent`, `Failed`, `DraftCopyRemoved`) is heard in `mm-server/src/heard.rs`.
  The crate depends on `mm-kernel` and `mm-content`, with `mail-parser`, `regex`, `serde_json` and `sha2`.
