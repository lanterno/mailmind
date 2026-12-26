# Writes, undo, and offline

- A change a person asks of the mail takes one path, online or offline: `mm_mailbox::commands` (`MailCommands`), over
  `mail_commands`. **Accept**, in one transaction: the command's row, and for a move the message's row marked
  `pending_removal` with its id and the undo entry, which names it. Every list, search, the conversation view, the
  brief, the delta and what drafting ahead picks from leave a marked row out (`AND m.pending_removal IS NULL`); a new
  list query does too. What the AI reads of a whole thread doesn't, since its fingerprint would change twice over one
  move and pay for a summary each time. A flag change shows on the local row instead, and `params` keeps the flags it
  replaced (`was`). **Try**: a job on the account's gate, which waits for the gate only `FILE_WAIT`, and for each of the
  server's answers only `TRY_TIMEOUT`. Past that the worker has it (`Outcome::Queued`). **Settle**, under the same gate
  and in one transaction: `applied`, where the message went and what the server did on the way (`outcome`), and the
  local rows, which follow the message to its new place (`MailCommands::settle`).
- What a person asks of rows of mail is one of the contract's commands ([clients.md](clients.md#how-a-change-works)),
  whichever client asks, and `mm_server::commands` runs it: filing, moving and a mark through `Filing::file_rows`,
  `move_rows` and `flag_rows`. Those are answered once accepted, never once the server has answered (`CommandDone`: how
  many it took, how many rows had nothing there any more, the copies `filed`, and the group one `undo` takes back).
  `Filing::try_accepted` tries them after, as work the request set going (`Work::spawn`, which a stop and a test's
  `settle` wait for). That try (`MailCommands::submit_after_answer`) waits behind what a person waits for on the gate
  (`Priority::AfterUser`), so a body read already waiting for the gate goes first, and the command's first try leaves
  the gate to a job a person waits on for `MailCommands::YIELD` (300 ms) before it takes it, keeping its place ahead of
  background work (`Gates::run_yielding`), so the next message's body, asked as the answer comes, is read before the try
  rather than after its whole exchange with the server; the command's other tries follow it with no pause. It tells what
  became of it through the events the clients read: a move's landing as `commands-changed` (a mark's as nothing, as who
  asked for it shows it already), a wait as `outbox` (the tray), and a refusal as `commands-changed` with `given_back:
  {op, why}`, the tray's words, which every client says (`OutboxTray.givenBack` on the Mac and the iPhone), the page
  once none of its own commands is still to be answered, as the refusal may be of one of them (`givenBack` in
  `actions.ts`). Tidy's run and a sender's cleanup wait for their tries (`MailCommands::submit`,
  `Filing::file_rows_now`). A sweep goes through none of this: it moves its mail on a session of its own
  (`mm_curation::sweeping`), as an expiry rule's rounds do, and each leaves what a change waits to take elsewhere
  (`SweptRows::leaving`), though the server has it in the Inbox still.
- A change is of one copy, and names it by its UID while its folder keeps its UIDVALIDITY (`params.uid`, `epoch`). A
  Message-ID may be on two mails, or twice in one folder, so it finds a message only where no UID can, as in a folder
  numbered afresh since, and nothing is ever removed by it alone. One type says which copy is meant (`command::At`): of
  a message's row, of a change, and of where the server said a move landed. How a folder's rows are numbered is kept
  from the first message a move leaves there (`Tx::relocate`, `sync_state.uidvalidity`), which may be before any sync
  has read it: whatever is asked of that message later is told apart from another's by it.
- On Gmail an archive takes `\Inbox` off (`Destination::drop_inbox_label`): the message stays in All Mail and under its
  labels. So one asked of it under a label is of its copy in the Inbox (`MailCommands::archived_copy`). Where that isn't
  listed here yet, its try asks the server whether it is there, for an Undo to put it back (`ServerAnswer::unlabelled`).
  Out of Spam or the Trash, whose mail is not in All Mail, it is a move there. Where the message is in All Mail is
  found by its Message-ID, the newest under it: with two mails there under one, it may be the other.
- What goes to Gmail's Spam or Trash is under no label from then on, whichever list it was asked in, so it leaves them
  all at once (`MailCommands::take_off`), and its Undo puts it back in the Inbox too where it was there. A Message-ID
  alone doesn't say that two rows are of one message: its date, sender and subject have to match too, no folder may hold
  two under it (`Tx::shown_elsewhere`), and a mail in Spam or the Trash has no rows elsewhere. Those rows go once the
  move took the message out of their labels (`ServerAnswer::went`), and are listed again where it had left by another's
  doing, or another change takes the move's place.
- The changes of one message need no order, so each goes by itself, and none waits behind another that keeps failing. A
  message has one move on its way at most, as it is off the lists from then on, and one mark of each flag, the last
  asked: a newer mark takes the place of an older one still on its way, with the flags that one replaced
  (`marks::queue`, for the Mailbox and for what a mute, a woken snooze or a filter marks), and a change asked again that
  of one given up on, or of one asked before the folder was numbered afresh (`At::may_be`). What takes another's place
  knows its server may hold that already (`take_the_place_of`). What is still to come of a message goes where it goes:
  as a move lands, or is taken back, its marks, and a move asked while that one was at the server, are aimed at the copy
  there is now (`aim`). While a move has begun and no one knows where it left its message, the marks wait for its end,
  which wakes the worker for them.
- A try that heard nothing back may still be going on over there. Its change is left alone for `AFTER_SILENCE` (60 s,
  `mail_commands.silent_until`), whichever try comes to it: a copy still being made, asked for again, would be made
  twice, and an older mark would land over the newer one that took its place, which waits the silence out too. That is
  apart from when it is next due, which a server that answers again brings forward (`release`). A try the process ended
  in the middle of is a silence as well, from the next start (`MailCommands::recover`). An Undo or a Discard in
  a silence says it is done only of what the server has done for certain (`STILL_AT_IT` else, a 502): a message found
  where it was may leave yet. Two limits are left. Where a move or its Undo landed unheard and the message has moved on
  since, what was asked of it before finds nothing at its UID and is taken for done: a mark is lost, and a move leaves
  the message where the other took it. And a message filed again as its folder, numbered afresh, lists it while the
  first move is at the server goes on from where that leaves it, so an Undo of the second puts it there.
- A connection failure is a `ServerError::Unreachable`: the worker has the command (`Outcome::Queued`). A refusal that
  someone waits for (`Outcome::wont_happen`: `refused`, `no_folder` or a removed account) leaves nothing behind: they
  hear of it, the message is as it was, and the undo entry and the row go. Where nobody is waiting, on the worker and in
  a try after its answer, a refusal, a give-up or a removed account puts the row in `error`, for the tray, gives the
  message back (`restore`), takes the move's undo entry off, since its asker is told it never happened, and publishes
  `MailboxEvent::Restored`, saying the change's kind and why (`MailCommands::give_up`). A mark nobody asked for
  (`marks::By::Itself`: a message opened is read, mail that comes to a muted conversation is, one woken is unread, and a
  filter marks what it was made for) is given back with nothing said but that mail changed, and nothing kept for the
  tray. A `no_folder` leaves nothing in the tray either, as no Retry would find a folder: once one of a request's moves
  meets it in a try after its answer, the rest of that account's are given back with no server asked
  (`MailCommands::forgo`), and the one event is all that is told.
- Undo of a move not yet applied gives it back too, and so does a Discard, of a mark as well. One a try may have reached
  the server with (`begun`, its answer lost) is put back there first (`commands/taking_back.rs`,
  `ServerOps::bring_back`): moved back if it moved, or its original's `\Deleted` taken off and the try's copy removed if
  only that far, and listed only where the server has it; a mark's old flags are stored again (`ServerOps::unmark`). A
  server that can't be asked leaves the change waiting (Discard's 502). An Undo of several waits out a silent
  server only once (`NotReversed::Silence`): the rest of its account's stay on the stack, and every other goes back.
- `begun` says a try may have reached the server: it is set once a try's session is open, never as a change is accepted,
  and a first try that opened none leaves it unset. So an Undo that comes before a move's try asks no server. The change
  is read again then (`MailCommands::begin`), so a mark whose place was taken as the session opened is never sent. A
  mark goes on the UID the command names, and searches for nothing. A move first asks what is at that UID
  (`ServerOps::apply`, in `mm_mailbox::server_ops`). Where that is nothing, its message has left, by an earlier try or
  by another's doing, and it asks only where it went, as of one that lands now. A MOVE leaves nothing at the UID it
  took, so one still there is moved as if for the first time. A COPY leaves its original there too, so where it is going
  to land is written down before it is asked: the folder's UIDVALIDITY and the UID its next message takes (`Landing`, in
  `params.landing`). Only a live copy that came there since, and that has the message's INTERNALDATE and size, which a
  COPY keeps, is taken for its own (`own_since`), and then the original alone is left to remove. Where that can't be
  told, as when another copy of the message was on its way there too (`forget_landings`), or the connection was lost
  with the server still at the COPY, the message is copied again: twice there, rather than nowhere. A send's `\Answered`
  (`SendEffects::mark_answered` in `compose_wiring`, the outbox's `Effects`) goes straight to the server, since the
  outbox retries it. Once it is stored the lists hear `flags-changed` for the original's folder, and the account's
  follow-ups are resolved at once (`FollowUps::resolve`), so Waiting lets the thread go with a `followup` event rather
  than at the next minute's round.
- `MailCommands` runs its queue when IMAP returns, using the `applied` flag as an exactly-once gate. It and Compose's
  `Delivery` each are a durable queue over their table, drained by a worker (`mm_mailbox::workers::run_forever`, over a
  `Queue`): one claim wins a row, a failure backs off from 20 s doubling to 15 minutes, and the last allowed attempt
  goes to `error`, where a person's retry starts the count again: the outbox's fifth, a command's hundred-and-first,
  about a day of tries. `/api/pending` lists the command log's unapplied rows for the panel the outbox button opens; its
  Retry (`MailCommands::retry`) hides the copy the move was asked of, or asks the mark anew where its message is now,
  and its Discard (`MailCommands::discard`, on the account's gate) takes the change back and its entry off the undo
  stack (`undo::forget`); one given up on was given back then, so its Discard changes nothing. The `forget` job removes
  rows finished a month ago (`mm_mailbox::forgetting`). The worker looks as it starts, whenever kicked and when the next
  queued row comes due (`until_due`), at least every 30 s. The outbox publishes `ComposeEvent::Failed` for an attempt
  that failed, as it does `Sent`. A send the server refuses for good (`mm_smtp::Error::permanent`: a 5xx, or every
  recipient refused with one) goes to `error` on its first try. The gate column (`applied`, `delivered`) is set the
  instant the one irreversible step returns, so the boot-time reset of running rows never repeats it, and for a command
  inside the IMAP gate, so an Undo or Discard waiting on it finds it set. The move is itself an IMAP op, so it runs as a
  job on the account's IMAP gate; the outbox's SMTP send holds none.
- Both queues have a lane for each account (`workers::run_forever`): what is due goes in its lane, a run at a time on a
  thread of its own, and the worker looks again whenever kicked, waiting for no lane. So a server that never answers
  holds up only its own account's rows, and what is queued for a lane still running goes once that has ended. A run is
  one row, or moves alike (below); the rows of one that can't go together go next, each alone (`Queue::take`).
- **Moves alike go together** (`commands::together`), or thousands filed with one command would take minutes. Alike are
  moves of one account, one verb, one folder and one destination, none of whose tries has begun (`command::runs`), up to
  200 at a turn of the gate (`command::TOGETHER`), so a body someone opens goes in between. They go on one session: a
  FETCH of their flags, one MOVE of their UIDs, and one transaction that settles them all (`ServerOps::apply_together`).
  Gmail's archive is one STORE that takes `\Inbox` off them. An Undo brings back so what landed so, by the UIDs their
  commands kept (`take_back_together`, `ServerOps::bring_back_together`), and drops those no server has heard of in one
  transaction.
  - Only what is plain goes so: a message at the UID its change names, on a server that offers MOVE and says where each
    landed (UIDPLUS). Anything else goes alone, by the path that asks first what became of it: a message that isn't there
    any more, a folder numbered afresh, a move whose try has begun.
  - So a batch keeps what one message is sure of. Each of them is marked begun before the MOVE is asked, and where each
    is to land on its way back is noted (`RETURNING`): a refused MOVE is asked again for each alone, and gives back only
    the message refused by itself, and one whose answer was lost is found out about a message at a time once the silence
    is over.
- A move or a copy of a message flagged `\Deleted` takes the mark off the copy it landed (`ServerOps::apply`), as a
  plain server carries every flag over. It knows the message's flags from what it asked first, and the copy's UID from
  the answer's COPYUID (`session::Landed`); where the server says none, it finds the copy by Message-ID where it went,
  of those that came since a COPY was asked. That copy is kept with the command (`outcome.copy`), so an Undo moves back
  that one, by its UID, and its row with it (`MailCommands::came_back`): another copy of the message in that folder
  stays where it is, and listed.
- A search by Message-ID that finds nothing is checked against the folder's newest 100 messages, whose own Message-IDs
  are fetched (`Session::with_message_id`, in `mm_imap::commands`). A Stalwart as it comes keeps no header in its search
  index and answers such a search with nothing, and a message just filed takes a moment to be in one: believed, that
  would refuse an Undo, leave an old draft beside the new and send an interrupted send twice. Many are searched for at
  once, forty Message-IDs to a search, and the headers of what it finds say which is which
  (`MailServer::under_message_ids`): a sweep's Undo, Gmail's archive and what an Undo reads back all ask so. A server that
  refuses such a search is asked for each alone.
- A sync stores no copy flagged `\Deleted` (its searches ask `UNDELETED`, `FolderPlan::search`): such a copy is on
  its way out, as a mail client hides it. An original a refused EXPUNGE left flagged in the Inbox is not listed beside
  the copy an Undo brings back. A sweep and an expiry rule's rounds look past it too (`Search::Undeleted` and
  `UndeletedFrom`): a server with neither MOVE nor UIDPLUS keeps every original so, and each would be copied to Trash
  again at every round.
- `SmtpTransport::send` (`compose_wiring`) tells apart the two sides of a message's last bytes. `before_dot` sets `outbox.wire_begun`
  just before they go, and with no answer after them the send is `mm_smtp::Error::Unanswered`: the row goes
  to `error` as `outbox_item::UNSURE`, listed `unsure`, and only a person's retry sends it again. A failure that had an
  answer clears the mark, and so does a failure before them (`outbox_item::failed_try`). `Delivery::recover` sends a
  row a crash left with the mark set to `error` the same way.
- `outbox.wait_kind` says what a queued send waits for: `grace` (Undo Send's window), `scheduled` (a time
  someone picked) or `backoff` (a try failed). The list says `scheduled` or `retrying` from it, never from how far off the
  row is due, and a retrying row offers Try now and Cancel.
- A queued send goes only while MailMind is open. The Mac app, asked to quit (`Quitting.settle`), first saves each open
  composer's draft on this Mac as an autosave does (`Composer.saveBeforeQuitting`: the core answers once the journal
  holds it, and the push job sends the server's copy once MailMind is open again; a read-only run keeps it here),
  waiting up to 5 seconds and asking before it quits with one that was refused (it is lost) or hasn't answered yet (it
  may be); then it sends a row in its
  Undo window at once (`/api/outbox/sendnow`) and waits up to 30 seconds for it to go; a `scheduled` or `retrying` row
  is asked about first ("Quit anyway? It sends when MailMind is next open"), and Don't Quit leaves every row as it was.
- What a delivered send still owes is each its own flag: its Sent copy, `\\Answered`, its draft's copy (`outbox_item::owed`). One that fails
  (a connection lost, not a refusal, which would answer the same again) puts the row back in the queue, its tries counted
  from the delivery, and the next pass does only what's owed, until it is done or goes to `error`. The retry looks for the
  copy by Message-ID first (`Copies::append_to_sent`). `outbox::listed` shows such a row as `sent`, or as `error` once a
  Sent copy gives up (what else gives up asks nothing of anyone, so that row stays `sent`), and `Delivery::cancel` never
  deletes a row past its gate.
- On an account whose server files sent mail itself, a person's Retry of an `unsure` send looks in Sent first
  (`Delivery::retry`, on the gate for `LOOK_IN_SENT_WAIT`). A copy there marks it delivered, only its bookkeeping
  is left, and the answer says `gone: true`. A look that can't tell sends it again, as they were told it might.
- A message goes out dated as it leaves: before each try on the wire the outbox restamps its own Date header
  (`builder::restamped`) and keeps the bytes, so the copy in Sent is the same and its Message-ID stays. A send scheduled
  for later, or one that waited out its server, doesn't go dated as it was written.
- A message MailMind sends for itself goes through the outbox too: a mailto unsubscribe (`SystemSend` in
  `mm_curation::cleanup_ports`, bound to `Outgoing::send`), keyed
  `unsub:<sender>:<account>`, waits out a server that's away and is filed in Sent.
- The read-only profile writes nothing to a mail server or anywhere else outside (decision D4); what AI is asked still
  goes to its provider, though no background job asks it anything; the brief and the since-you-looked line a client
  asks for still go.
  A session opens every mailbox read-only and refuses any write
  before it is sent: `mm_mailbox::session::ReadOnly`, whose refusal
  counts as unreachable (`ServerError::Unreachable("ReadOnlyError")`).
  `SmtpTransport::send`
  (`compose_wiring`) and `OneClickHttp::one_click_post` (`cleanup_wiring`) refuse too, and the outbox refuses before a row
  is written (`Delivery::enqueue`).
  Above them, a change a person asks for that would reach a server is refused before anything is queued or hidden
  here, so nothing waits for a full run: a move or a flag change and the tray's Retry (`MailCommands`' accepts and
  `retry`), a send, a reply, Send later, an invite's answer or an unsubscribe by mail (the outbox's `enqueue`, and its
  Retry and Send now), a draft's discard that would take its copy off a server, a mute, a snooze (its waking marks the
  mail unread on the server), a cleanup, a sweep, a folder made, renamed or deleted, and a plan the Assistant froze.
  Each answers 409 `/problems/read-only` ("MailMind is running read-only", `read_only: true`): `answer::failure`
  in `mm-server`, from `mm_kernel::errors::READ_ONLY`. What only changes
  this Mac still works: a draft saved here, a rule, reading, AI.
  What a full run queued waits for the next: neither queue drains read-only, and a try that got as far as a server
  would meet `ReadOnlyError`, which counts as unreachable, and stay queued. Nor does what a sync or a job does on
  its own queue anything: a person's filters ask nothing of new mail
  (`Ingest::reading_only`), mail arriving in a muted thread is marked read here alone
  (`SyncStore::settle` with `queue` false), and the snooze job wakes mail unread here alone
  (`AttentionBook::wake_due` with `queue` false). The next read of the server's flags takes those marks back. An
  Undo that would ask a server (a move or a Gmail archive a full run applied, a sweep's way back, a mute that marked
  mail read) is refused with the same 409 before any server is asked, and stays on the stack for a full run; one that
  changes only this Mac (a move still waiting, which is cancelled, a snooze, a block) goes back as ever. A draft saved
  read-only is kept on this Mac until it is saved again in a full run (below). A new write path refuses with
  `READ_ONLY` first.
- A server NO or BAD means the message didn't move, but for a refused EXPUNGE, which leaves the original flagged
  `\Deleted` until the folder's next one (`session::remove`). Out of a folder a person may only read, as its SELECT says
  (`MailServer::lets_go`), no COPY is asked, which would be left where the message was going. A session returns a
  refusal as `ServerError::Refused`, `ServerOps::apply` answers `Outcome::Refused`, and the message is listed again as
  it was, its star or read mark too: what waits for the try (a cleanup, Tidy) counts it, and a person hears it as
  `given_back`. Never send a bulk `EXPUNGE`: `MailServer::expunge(uids)` removes the UIDs named and no others, and
  `session::move_by_copy` flags the originals only after their COPY succeeded.
- A folder a person makes, renames or deletes (`/api/folders/create`, `rename` and `delete`;
  `FolderChanges` in `mm-mailbox`) takes the same path, `MailCommands::change_folder`, as a job on the account's gate that a
  read-only process refuses before anything is sent. Nothing queues and nothing is undone: a person waits to see the
  folder, and a change tried later could meet a folder changed since. A rename whose answer was lost is asked after: one
  the server lists under its new name was done. A name goes as the server's LIST gives it, through
  `mm_imap::list::mailbox_arg`: a new folder where the account keeps a person's own (under Proton Bridge's `Folders/`, the one place
  Bridge makes one, or under `INBOX.` on a server that keeps every folder there), and a rename keeps the folder under its
  parent. A rename to the name a folder has, as a person reads it (`roles::own_name`: LIST's modified UTF-7 and escapes read),
  sends nothing. The folders that play a part (the Inbox, Sent, Drafts, Archive, All Mail, Junk and Trash), one at the
  top named as one of them and the account's own Trash are never renamed or deleted, nor is a folder the server keeps:
  one with any SPECIAL-USE attribute (Gmail's Starred, `\Flagged`, and Important among them) or one in Gmail's
  `[Gmail]` tree. Nor is one with folders inside it deleted (`mm_mailbox::folder_change`). `/api/folders` says of each folder
  whether a person may change it (`changeable`) and its `own_name`, so the Mac app's rail offers its menu only there. A
  folder that holds mail answers a 409 with how many (`messages`) and whether they go to Trash (`to_trash`) until the
  person confirms (`confirm`); then its mail moves by UID first to the Trash the server lists (`roles::trash`, as a
  trash and a sweep find it), and the folder is deleted only if none is left. On Gmail a folder is a label, so nothing
  moves: the DELETE goes alone and the mail stays in All Mail, as Gmail's
  own delete does, since a move to Gmail's Trash would take each message out of the Inbox and every other label. A
  delete that stops once mail has gone says so: the server keeping the folder is a 409 saying how many went
  (`trashed`), a lost connection says some may be in Trash already, and either way the folder's rows go so it is read
  again. Everything here that names a folder follows its rename (`RENAMES` in `mm-store/src/mailbox_folders.rs`): its
  mail, that mail's snoozes, and what the change queue and an Undo have still to ask of it or take back. A deleted
  folder's rows go.
- The queue's idempotency key carries its request's name: a day's Tidy, a program's filing, and a name of its own for
  every other. So only a request that says it is the same one again finds what it queued before
  (`command::idempotency_key`).
- `Ingest::ingest_message` (undo's one-message re-ingest) never moves the sync watermark, nor says that a folder was
  read (`scan_state`); only a sync that saw every UID may.
- A sync asks for what is above the folder's watermark, and Gmail gives a message that comes back to a folder the UID it
  had there: by an Undo whose answer was lost, or in another client. So of what changed since the folder's mark
  (CONDSTORE) it also reads what isn't stored here (`Ingest::came_back`).
- A folder its server numbered afresh (another UIDVALIDITY, `session::renumbered`) is read afresh by its next sync, and
  as only the Inbox is synced unasked, a reconcile that finds one so has it caught up (`FolderSyncs::catch_up`). Until
  then a UID stored of it may be another message's: a change finds its message as above, one opened is found by its
  Message-ID (`session::uid_now`), and the body backfill and a list's way out read nothing there.
- A folder's first scan has begun (`StoredLists::scan_begun`) once its `scan_state` is
  `synced` or `down-to:<uid>` (`Scan::begun`): the first open stores its newest step and leaves the rest to the `older-mail`
  lane (below), which it sets going at once, and every later open is a catch-up. A scan cut to warming's newest
  messages sets `recent-by-date` (below), and a failed scan or a one-message re-ingest leaves `scan_state` be. A folder no scan has begun is read as a
  first scan whatever its watermark (`sync_plan::plan_folder`), so one a quit left with a watermark and `never` begins
  its scan at its next sync, the Inbox's background sync too. A sync as a folder opens that panics ends as one that
  failed, so the folder's next open syncs again rather than join it. A list opened waits for a first scan up to
  `Waits::first_scan` (`mm_mailbox::opening`). Past that it holds what is stored and says `syncing`
  (`OpenedList::sync`); of a scan that failed it says `failed`.
  Opening a folder already read, other than INBOX, catches it up the same way, an incremental
  sync waited for up to `Waits::catch_up` (`catching_up` past that), at most once
  every `Waits::catch_up_every` unless `Folders::touched` says MailMind put mail in it. The same catch-up runs with no
  one opening the folder where a copy MailMind put there can't be read (`FolderSyncs::read_again`).
  Each sync ends by publishing `folder-synced` with how many it stored.
- An Inbox's first scan stores mail that was there before, so it is no new mail: the sync counts
  none ("0 new") and publishes no `new-mail`, so no badge or notification follows, only `sync-done`. So a list open as
  it runs doesn't wait for `new-mail`: the page reads its lists again on a `sync-done` that stored any mail (`kept`
  or `junk`), and the Mac app on every `sync-done`; both on each `folder-synced` that read its folder.
- Mail an Undo puts back is no new mail either. Undo reads it back at once (`Ingest::ingest_messages`), and as its server
  gave it a new UID, the Inbox's next sync reads it again, finds that copy stored (`Stored::again`) and leaves it out of
  `new-mail`, so no client says "1 new" of it.
- A UID says when a message joined the folder, not how new it is: Proton Bridge, when it is first set up, numbers the mail
  it finds from the newest back, so a folder's highest UIDs are its oldest mail. So a scan cut to the newest N
  (`Ingest::newest`) goes by when the server says each arrived: `SEARCH SINCE` over a range that widens
  (`sync_plan::REACHES`) until it holds N, then INTERNALDATE for those. The watermark still rises to the folder's highest
  UID, or the next sync would take the mail left out for new, and only with the scan's last step, so one cut off is
  read again. `recent` is what such a scan left while it took the highest UIDs (#121): the next warming reads that folder
  once more. An Inbox's first scan still goes by UID, as it reads every message in the end.
- A first scan reads newest first, in steps of `sync_plan::CHUNK` (500). The sync stores the newest
  step and leaves `scan_state` at `down-to:<uid>`, the lowest UID it stored; the `older-mail` lane reads on below it
  (`Ingest::read_older`), a step at a time, each step's messages, its watermark and its new `scan_state` committed in
  one transaction (`SyncStore::store_step`), so a quit goes on from the last step stored. A step names the
  `scan_state` it expects (`holds`), and a sync that read the folder afresh meanwhile makes it store nothing. Its
  last step leaves `synced`. While it reads, `/api/digest`'s `status` gives the account `done` and `total`. An Inbox
  message's text comes from its first 64 KiB (`MailServer::heads`, `BODY.PEEK[]<0.65536>`), so a first scan
  downloads no attachment. Of mail older than `ingest::RECENT` (sixty days by its Date: the longer of how far back the AI
  summarizes in the background, thirty, and how far back Today & next reads invites, `AGENDA_DAYS`, which
  `assistant_wiring` asserts it covers) it reads only `OLDER_HEAD_BYTES` (`BODY.PEEK[]<0.16384>`), enough for the
  preview; one of those cut off with less of its text than a list shows (`listing::SNIPPET_CHARS`) is read again at
  64 KiB, unless a later part follows the one its text comes from, so the text is all there (`mime::text_ends_in`):
  a long header block, an HTML head's style, a newsletter's styled tables. The preview's reading of a cut-off opening
  leaves out a style, comment or tag it ended inside (`mime::text_body`). A Date that won't read counts as recent, and
  Undo reads what it brings back at 64 KiB whatever its age. Only one whose cut-off opening says it may carry an
  invite is fetched whole; an invite past the sixty days, which Today & next doesn't show, whose calendar part starts
  past its first 16 KiB says nothing there, and waits for the backfill like other mail. A FETCH of openings the server refuses (Gmail's
  "Some messages could not be FETCHed") keeps what it sent and asks for the rest a message at a time, so a message it
  can't send costs only its own text. A read of older mail does the same with headers and leaves out a message whose headers are still refused, unless the server sends none of the step, which
  then stores nothing and waits for the next round. A connection lost part way stores nothing of its step, which the
  next sync or round reads again.
- What a folder's sync asks the server for is `mm_mailbox::sync_plan`, a pure value from what the select said and what is
  stored: `plan_folder` the mail to fetch, `plan_flags` how to read flags. `Ingest` does the asking and the storing.
- An incremental sync reads flags again (`Ingest`'s `refresh_flags`). On a CONDSTORE server it compares
  the select's HIGHESTMODSEQ with the mark in `sync_state.highest_modseq`: nothing if they
  match, else what a search for what changed since names (`Search::ChangedSince`), however old. A server without it (Proton Bridge), or one
  refusing the search, has its `FLAG_REFRESH` newest stored UIDs read instead, and a window of `OLDER_FLAG_REFRESH`
  stored below them (`sync_plan::older_window`): each sync's window starts below where the last one got to, and one
  that comes short, having reached the oldest, sends the next back to the top (`next_window`). Where it got to is kept
  in memory (`Ingest`'s `older_flags`), so a restart starts again below the newest. A batch of the window whose flags
  the server refuses is passed over, never holding back the newest or the rest of the window, and read when the window
  comes round to it again; a refused batch of the newest leaves the whole read for the next sync. So a mark another
  client changed on older mail is read within a few syncs, and what is built on the stored marks (a sweep's preview,
  `ScannedInbox`, and the Curate card's count, `StoredPlans`) follows it.
  It reads the stored rows
  before the flags and writes each change only where the row still holds the flags it read (a click may
  land meanwhile, since the sync takes no IMAP gate), skipping rows with a flag change still queued or a
  move pending: the window's rows are read with the changes queued then (`flag_rows_below`), as the newest are, so one a
  person made between the two reads is skipped too. The mark stays behind those two and a refused search, so what was
  skipped is read again. A sync that changed any publishes `flags-changed`, which lets the counts `/api/stats` keeps go
  (`Heard`), and the page reloads an open list and the counts on it.
- The body backfill (`mm_mailbox::backfill`, with `fetching`) goes by `mm_mailbox::body_backfill`. Each account takes its turn at a round,
  so no account's backlog, outage or busy gate holds another's mail back. A busy gate ends only that account's
  turn. A lost connection sets its message aside, a minute doubling up to six hours, and rests only its account for a
  minute. A body the server didn't give waits six hours. That is kept in memory, so a restart tries everything again.
  A round asks for about
  four dozen (`ROUND`), of the last twelve months only (`REACH`), a folder's up to twelve (`BATCH`) in one FETCH of their first 64 KiB with
  each one's whole size, on the account's kept connection. With the gate held it looks at each message again and asks
  for none opened, moved, removed or in a folder renamed since the round found it. An opening that holds the whole
  message (`Opening::is_whole`:
  it ended before 64 KiB, or is exactly the size the server says; a size shorter than what came, as an estimate can be,
  counts it cut off) is kept as its body; one cut off is fetched whole, about 2 MiB a FETCH, where the message is at most
  256 KiB (`WHOLE_MOST`); a larger one keeps only its opening's text (`KeptBodies::keep_text`), which search indexes,
  and its attachments are fetched when it is opened. A batch the connection was lost over sets each of its messages
  aside, and each goes alone from then on. A sync of the Inbox keeps the opening it reads as the body where it holds the
  whole message (`Incoming::body`), with the row in the step's one transaction, so that mail is never asked for again;
  one cut off (at 16 KiB for mail past sixty days, as above) keeps only its snippet and waits for the backfill, or
  for being opened past the backfill's twelve months, unless it carries an invite, whose calendar needs its
  whole body at once. Mail is worth less the older it is (the owner's call, 2026-12-07): mail past those twelve months
  that is never opened keeps the text its 16 KiB opening reached, at least a list's preview of it, so search and Ask
  may see less of it than of recent mail. A draft's opening is read the same way in any folder, so the Drafts list says what each says,
  and so is each message Undo reads back (`ingest_messages`), junk too, so its row shows as it did before it left
  (`sync_plan::reads_text`). One whose row followed it back has its text still, so only its headers and its flags are
  read (`ingest_followed`).
- Undo is a LIFO stack in the database (`undo_entries`; `mm_mailbox::undo`), so it outlives a restart (decision D3). It
  holds 50 groups (`undo::UNDO_MAX`, an action alone counts as one) or 24 hours of them (`KEEP_FOR`), whichever comes
  first, and an entry leaves it, committed, before any server is asked to reverse it. The stack knows nothing of what an
  entry means: `mm_server::app` hands it a `Reverser` for each kind, the Mailbox's in `mm_mailbox::reversal`
  (`Reversals`). A command pushes one grouped entry with children, at one write however many. The stack has one writer,
  `mm_mailbox::undo::push`: a snooze's and a mute's entries go on through it too, in the write block that made their
  change, and a cleanup's and a sweep's in one of their own once theirs is made (`mm_store::blocks::push_undo`).
- The core names each group, `command:` and eight random bytes for a command's, `sweep:` for a sweep's, since the stack
  outlives a window and a restart, and says it back with the answer. An `undo` command names the group a client offers
  (`Undo::undo_group`, wherever it stands on the stack: Tidy's review strip too), or none for the last thing done that
  can be undone (`Undo::undo_last`), whichever of a person's apps did it.
- An Undo tries every child, newest first. Those it couldn't reverse (a refusal, not found, a failure) go back on the
  stack as a smaller group, and the answer counts both (`count`, `failed`). When none went back it is a
  `Kind::Conflict`, or a 502 whose words say that the mail server didn't answer or couldn't be reached, which every
  client shows, and with nothing to undo a `Kind::NotFound` (`empty`). A reversal reports a server NO as not reversed (`MailCommands::take_back`,
  `ServerOps::move_back_many`), never as done. A group with nothing left to take back, by an Undo of all of it, a
  refusal or a Discard, is told to every client (`undo-gone`), and none offers its Undo any more. What goes back on the
  stack stands where it stood, as old as it was, with what was pushed under its group meanwhile beside it
  (`undo::give_back`), and one that panics stops no other. A read-only process refuses one that would ask a server
  (`READ_ONLY`, in `Reversals` and `Muting::reverse`) before it is tried: an entry goes back on the stack and the answer
  is the read-only 409, and a group keeps those members on the stack and answers the 409 only when none of it went back.
  A group that partly went back says how many of its members wait for a full run (`waiting_for_full_run`), so the
  clients say so rather than to undo again.
- A sweep caps itself at 500 a run (`sweeping::SWEEP_MAX`), since a click waits on its Undo.
- A kind of entry may go back many at a time: `Reverser::at_once` says how many, and `reverse_together` takes as many of
  a group's children of that kind on one account, newest first, at one turn of the account's gate, each still counted on
  its own. One it says has to go back alone does so at the next turn. The clients hear of each turn (`undo-done`), so the
  lists fill as a long Undo goes on. A command's moves go 200 at a turn (above). A sweep's children are `sweep_back`
  (`Reversals` in `mm_mailbox::reversal`): one session finds each in the Trash it went to by its Message-ID and
  moves them back 200 to a MOVE (`ServerOps::move_back_many`), a refused batch one at a time, and one more session reads
  them all in (`Ingest::ingest_messages`), so an Undo of 500 is two logins, not a thousand. One not in the Trash but still
  in the Inbox is back already: a sweep the server stopped part way looks at the Inbox again on a fresh session and
  gives a way back only to what left it, and gives one to all it meant to move only when the server can't be asked.
- A bulk command's confirm carries out a plan (`mm_assistant::bulk`, over `action_plan`; `/api/ai/do-plan` →
  `/api/ai/do-confirm`). The preview freezes each copy it matched, by its key, folder and uid, and the page sends back
  only the plan's id, so mail that came later changes nothing. A plan is good for one confirm within ten
  minutes (`action_plan::TTL`), and a restart ends it (410). A copy that has gone from where it was seen, or has another
  uid there since, is left where it is, and counted as `gone`, as is one on its way out, but for a mark, which follows
  it. The confirm is the one command
  the plan's verb is (`mm_server::commands`), over every message it froze, so one `undo` takes all of it back. A filter
  reaches Sent, Drafts, Trash and Junk only by naming a folder, a verb never reaches its own home
  (`action_plan::out_of_reach`), and each message counts once, by the copy search would show.
- A command's rows go as one, however many it names: one transaction reads what each stands for and accepts the change
  of every message (`Filing::accept_rows`), a move's under one undo group whose entry is written once, so a crash can't
  leave half of them marked. A row is a copy alone, or with its conversation all of the conversation's messages in the
  copy's folder: the one the copy is in now, since arriving mail may have joined it to another, or where the copy has
  gone the one the row names, and the copy alone where it has no thread id. The answer is then, and the messages are
  tried after it, moves alike together (`Filing::try_accepted`): a refusal gives back only its own message, and a try that
  fails leaves its messages queued, with the rest still tried. The tries of one command take about as long as one: past `FILE_WAIT` the
  rest go to the worker (`MailCommands::leave_to_worker`). Nothing limits the rows but the request's body.
- A mark is asked of what makes a conversation's row read as it does (`Filing::flag_rows`). It reads as read when none
  of it is unread, and as starred when any of it is, so marking it read, or taking its star off, takes each message that
  stands in the way, and the other way round the message the row shows. A snooze takes all of the conversation a row
  stands for, in every folder (`Snoozing::snooze`), and junk the row's own message, whatever the row stands for.
- Every account's Inbox is one list and one query (`MailList::Inboxes`, `Lists::open_held` and `held_rows`), read from
  what is stored: an account on its first scan starts one and holds up no one (`sync: "syncing"`). So is who you wait on
  (`/api/waiting-on-others`).
- Send-time checks: the composer's `send` (`features/compose/machine.ts`) runs `runChecks` synchronously, before `close(true)`,
  so nothing is awaited before the composer closes and a double submit still can't happen.
  `/api/contacts/known` (the "new" marks) is a read-only POST: pure SQL, no IMAP gate.
  `Sending::send` refuses a `send_after` that has passed instead of sending now.
- A draft is local first (decision D5). `Drafting::save` writes a save to `draft_journal`, one row a draft
  (the newest replaces the last), and that alone makes it saved, whatever the server is doing. The row is what the draft
  still asks of its server: a save's bytes and record, or `discard`. An autosave (`autosave: true`) comes due a minute after
  the last push (`PUSH_EVERY`). Any other save tries at once, on the account's gate for `PUSH_WAIT`, and answers
  `pushed: true`, or else `pushed: false` and the `draft-push` job (`Drafting::push_round`) has it, backing off from 20 s to 15
  minutes for as long as a server refuses or is away. The job waits its turn for the gate for `PUSH_WAIT` too, at
  `AfterUser`, ahead of the upkeep waiting but behind a person's own change, so a draft closed reaches its server in
  seconds while the account is busy. A push that lands deletes the row only if no newer save has replaced it. Read-only the job
  doesn't run and a save is kept on this Mac: it asks no server, and its row's due time is `draft_journal::KEPT_HERE`,
  which never comes, so no full run pushes it either. The tray lists it at once, `kept: true`, until a save in a full run
  gives it a due time again, an autosave the one a first save gets. A discard that would take a copy off the server is
  refused (one with no copy there goes at once).
- A draft keeps whatever was typed, as Mail does: a recipient that isn't an address yet never stops a save. The builder
  (`builder::recipients`, with `draft` true) writes each such chip of To and Cc on one line (`one_line`: control characters and
  line separators a space) into a header of MailMind's own, `X-MailMind-Draft-To` and `X-MailMind-Draft-Cc`, which
  another app shows none of; one of Bcc goes only into the save's record, never the bytes. Reopening reads them back
  after the addresses (`mm_compose::resume`, `resume::bcc_of`). A send is refused at the first, in words naming it as it
  was typed, on one line, cut short past 80 characters (`SHOWN_MOST`).
- A try adds its Message-ID to `tried` before the APPEND (`draft_journal::trying`), keeping every earlier try's, since each
  save has a Message-ID of its own and each failed try may have left its copy. The next try looks for each of them in
  Drafts: the one of this very save stands, and every other goes once a newer copy has taken over. A discard and a send
  take them all too, and the row leaves only after the copies have (a server that refuses has the last word: the row goes,
  and the copy stays listed).
- A save names the `version` it saw (`base_version`). One that never saw the latest gets a 409 with `conflict: true`, unless
  the last save was this composer's (`saved_by`), whose answer was lost. Autosave then stops, a closing save fails into
  `failedSend`, and only a save someone asks for leaves `base_version` out and overwrites.
- A send about to go holds its draft: the job leaves it, a save answers 423, and delivery removes the copy and the row, the
  journal with it. One scheduled more than a minute off lets the copy catch up. Both clients save a Send Later's draft
  first, a save asked for, so its copy waits on its server with the words that go.
- Reopening prefers the journal when the copy opened is the one pushed. Where another app changed it, `Drafting`'s `keep_apart`
  gives the waiting save a row of its own, so both stay. `/api/outbox` also answers `drafts` (`Outbox::tray`), what should
  have reached its server and hasn't and what a read-only run kept here (`kept`), for the tray, and `/api/draft/resume`
  opens one by `draft_id`: from the journal while a save waits there, else from its copy, which is listed first where it
  isn't yet, as in a Drafts no list has opened (`Drafting`'s `resume_reached`, a full sync of that folder under the gate).
  A copy gone from its server by then answers 404, listed here or not, and its row answers no message any more
  (`draft_answers_nothing`).
- Reply opens the reply already saved to a message, never a second, empty one. Every save writes the Message-ID its
  In-Reply-To names into `drafts.in_reply_to` (migration 52), which outlives the journal: where a pushed draft's copy
  isn't stored, as in a Drafts no list has opened, nothing else here says what it answers. The message as it opens (`/api/message/body`) names
  the newest such draft as `reply_draft` (`Drafts::answering`): MailMind's own by `draft_id`, and another app's, listed in
  Drafts with that In-Reply-To (`thread_links`), by its copy (`in_drafts`), with how many `more` answer it. None a send
  holds or a discard is taking. Both clients already read that answer for the quote, so knowing costs no request. The
  page's `reply` and the Mac's `Composing.reply` wait for a closing save, open that draft through `/api/draft/resume`,
  start afresh on a 404, and on any other refusal say the reply waits in Drafts rather than open an empty one; a quick
  reply's line starts a reply of its own, and a reply written ahead never replaces the saved words.
- Reopening a draft (`/api/draft/resume` → `Drafting::resume`) reads the draft's own bytes, never
  the original. At each push `Drafting` records beside the `drafts` row what the composer held
  (`own_text`, `tail_text`, `tail_html`, `bcc`, `raw_sha`). That record is
  trusted only for the very copy it describes, the same UID or the same sha256 (`resume::trust`). The composer
  sends `resume` (threading and the quote's text) on every save and send. `Composing::spec`
  then builds `own + tail`, with HTML only where the journal or the row vouches for that exact tail. The
  original is looked up by `(account, Message-ID)` for `\Answered` only. `Drafting`'s `live`, the
  "is this copy still there" probe, is a stateless 10-second connection outside the IMAP gate.
  Under the gate `Drafting::resume` re-reads the `drafts` row and answers 409 if it is gone or moved,
  so a push and the outbox's draft cleanup also move that row's copy only under the gate. Edit
  answers 423 while a queued or sending outbox row holds the draft. A save appends the new copy
  first and only then removes the old one (`Copies::append_to_drafts`), wherever it was, so one that
  fails or a crash leaves the old copy, at worst beside the new. In Drafts it removes every copy under the Message-ID the
  draft was saved with too (`UNDELETED HEADER Message-ID`, asked before the APPEND): another app may have left more than
  one there, Thunderbird its earlier saves, and a draft opened from one of them would otherwise stay on the server twice.
- A message is a draft if the server flags it `\Draft` or its folder is the account's Drafts
  (`Drafts::is_draft`): the role the last LIST gave it, else `roles::names_drafts`, the whole name
  at the top of the tree or under INBOX or Gmail's parent. A name that merely holds "draft" counts
  for nothing, and a removal has no Undo, so Discard, a Send and a replacing save remove a copy only
  if MailMind saved it, the server flags it or its folder is Drafts (`Delivery::draft_copy_is_ours`).
  Older `drafts` rows may name received mail: those are forgotten and the mail stays.
- A reply or forward names its original by key (`original_key`) until its first save, whose answer carries `resume`
  (threading, the quote) and a forward's `files`; the composer then works from those, as a reopened
  draft does, and needs no row. The outbox row keeps the original's account, Message-ID and thread
  (`orig_*`) and its key (`original_key`), so `\Answered` and the follow-up land after an
  archive deleted the row.
- A copy that leaves the server takes its `messages` row with it, in the step that records the save,
  discard or send, and `reconcile` names the folder so a list of it on screen hears it. Every push names its Drafts so,
  a first push too, which removes none. A copy the server wouldn't remove stays listed.
- A copy MailMind files is stored before any list is told of it, so a list hears it with no sync of its folder: a
  draft's as it is pushed, before the rows of those it replaces go, and a message's in Sent (`Delivery::show_sent`),
  whether MailMind filed it or its server did, once its send owes nothing more, and apart from the outbox's pass, so a
  server slow to give it back holds up no other send. `Copies::read_in` reads back that one copy (`Ingest::ingest_filed`),
  by the UID its server's APPENDUID gave, else by its Message-ID, and only where a list has opened the folder
  (`StoredLists::scan_begun`). Nothing is stored in a folder its server has numbered afresh since it was read, where the
  copy's UID may be the one another message's row still has. One that can't be read back, or a message an Undo or a
  Discard put back that can't, is read again in the background by its Message-ID, as Gmail gives a message back to its
  Inbox under the UID it had, below what a sync asks for; and where that fails too its folder is caught up
  (`FolderSyncs::read_again`). `folder-synced` says how it went. A server that files sent mail itself (`saves_sent`) may
  not have yet: Sent's next open catches it up (`Folders::touched`).
- What a person writes is so in its conversation at once, and nothing takes it for what they answer, put aside or said. A
  reply answers the conversation's latest that is neither a draft nor their own (`reply_key`, `listing::answered_next`). A
  thread that waits on an answer shows by its latest that is no draft, in Waiting, the brief and the review alike
  (`latest_of_thread`), and one in Reply later by the other person's latest, which is what was put aside and what filing
  the row files. A reply MailMind sends meets the pin or the nudge of its thread at once, whichever message it answers
  (`Effects::answered`); any other message of theirs only where it came after what that is about
  (`attention::resolve_sql`), and one that began the conversation keeps no nudge from its answer (`detect_sql`). The AI
  reads no draft among what a conversation says. And a message whose only copy is in Sent hasn't arrived yet, so a
  person's filters judge a note to oneself as it comes (`SyncStore::is_known`).
- A composer's saves go in turn. `save` (`features/compose/machine.ts`) chains on `x.saving` and names the copy the
  last save left, autosave skips a tick while one is in flight, and Send and Discard wait for it.
  It clears `dirty` only if `x.edits` hasn't moved since it began, so call `markEdited(x)` at
  every edit, never `x.dirty = true`. A closing save that fails goes to `failedSend`, with the
  float's Edit. On the server a first
  save finds an earlier one's row by the composer's key (`drafts.idempotency_key`),
  as `Sending::send` does when it has no `draft_id`.
- A composer replaced after an `await` (Undo Send, a failed send's Edit → `makeRoom`) must
  close and open in the same task. In the gap `lib/backTrap.ts` would give back the tab's extra history
  entry with `history.back()`, a traversal is asynchronous, and a `pushState` lands before it does and is undone.
- **`pk` is not stable.** Reconcile can renumber rows, so anything durable keys on
  `(account, message_id)` — see `Tx::message_by_msgid` in `mm_mailbox::command_ports`. A stored AI answer is checked
  against `mm_assistant::digest::fingerprint`, which names messages by Message-ID: a thread
  summary, a reply drafted ahead, the brief, the delta and the review all use it.
  A stored brief and a stored review name their messages by
  key and folder (below), and a read gives the copies they have now (`copies_now`).
  No column names a message by pk: a send goes by `orig_*`, and with no Message-ID to go by by
  `original_key`, a draft by its own In-Reply-To, a reply drafted ahead and a follow-up by thread or Message-ID.
  `in_reply_to_pk` is the pk a send's `original_key` gives as it comes, which `Composing` and `Delivery::enqueue` find the original by.
- **The API names no pk.** A request names a message by its key and a copy by its key, folder and uid, and so does every
  answer: a list row, the reader, filing's `filed`, a thread's `reply_key`, the brief, the review, Ask's sources, the
  Document Hub, an invite and `draft-ready`. The uid tells apart two copies in one folder under one key, which a sender
  who reuses a Message-ID makes. `mm_store::copies` looks up the pk the row has as the request comes. What acts on a
  copy (a command's row, the reader's body, frame and attachment, a draft reopened) takes the row with
  that key, folder and uid and no other. With no uid it takes the only copy in that folder, and of two neither
  (`copies::copy_pk`). A uid from before a new UIDVALIDITY names nothing, even where one copy is left. One that acts on
  the message (a summary, a reply drafted now or ahead, an RSVP, a send's `original_key`, mute, reply later, a
  follow-up's dismissal) takes the copy the uid names where it is there. Failing that, its copy in that folder, else
  another, a listed one first, then the newer (`copies::message_pk`). One that isn't there is a 404, or for drafting
  ahead `none`, and nothing is done. The page always sends the uid, and the place its URL names holds what is open the
  same way, as does a link typed the readable way (`?key=<key>&folder=<folder>&uid=<uid>`, with
  `&c=<thread>&ca=<account>` for a conversation). So a kept link opens the copy it named or nothing, never the one
  beside it, and a link with no uid or an old `?m=<pk>` opens nothing.
- **A message's key outlives its rows.** `mint_key` (`mm-store/src/mailbox_sync.rs`) gives one key per account and Message-ID
  (`mm_kernel::identity`; a message with none goes by its envelope), and
  `messages.message_key` names it on each copy. What the AI
  said is written under the key (`assessments`), and every query joins that on `message_key`, so a move, an Undo, a
  renumber or Gmail's All Mail copy pays for no second call. `needs_summary` offers one copy of each, and no
  row without a key. A key with no copy left waits 30 days (`gone_at`, `forgetting::KEPT_FOR`) for one to come back, then the `forget` job ends it.
  Message rows in the API carry the key as `key`,
  and the copy's `folder` and `uid`. New durable state about a message keys on it.
- **A snooze outlives its row.** `set_snooze` (`mm-store/src/attention.rs`) writes a `snoozes` row (by key and folder),
  and every query asks that (`not_snoozed`, `snoozed` in `mm_store::conditions`), so a resync keeps it, each copy
  in that folder is hidden and a copy filed elsewhere isn't. The Snoozed list has a row for each conversation with
  anything snoozed, and reads when the first of it wakes as `snoozed_until`, which `listing::wakes` makes the row's
  `when` of. An Undo of filing brings it back; one come due with no copy in its
  folder ends at `AttentionBook::wake_due`. The undo entry names rows by key and folder too (`where`). A message that
  wakes is unread on the server as well: `Snoozing::wake_due` queues the mark for read mail, or the next sync that read
  its flags would take it back. A read-only process marks it unread here alone and queues nothing (`queue_or_show` in
  `mm-store`), and its next read of the flags takes the mark back.
- **Muting tells the server too** (decision D6). `Muting::mute` queues `\\Seen` for the thread's
  unread members, and `silence_muted` (`mm-store/src/mailbox_sync.rs`) for mail that arrives in it later, once, as it
  arrives: one its server refuses is unread again and left so. The undo entry names those members by key and folder, and Undo marks
  unread again only them. The mute, its marks and its undo entry are one write block (`AttentionBook::mute`, as a
  snooze's are), so neither stands without the other. Read-only, a mute and the Undo of one that marked mail read are refused, and
  what arrives is marked read here alone, queueing nothing.
- **A thread id is sticky.** A sync hands `thread_stored` (`mm-store/src/mailbox_sync.rs`) what it stored, and any of the account's mail with no
  id yet goes along (a sync that died). `Threader` (`mm_mailbox::threading`) mints an `rf:` id from the
  union-find root of what arrived for the thread (the smallest Message-ID it names) once, and keeps it as the thread grows;
  a Gmail thread id gives `gm:` instead. `thread_links` holds each id a threaded copy names, and goes with
  the copy, so a sync reads what its mail names and the threads that touches, and a reply writes only its own row. An id
  goes only when a merge absorbs it (two threads joined, or one that gained a Gmail id). The survivor is a `gm:` id over an
  `rf:` one, the smallest of several `rf:` ones, and of two Gmail threads joined by headers the one that comes later in
  store order. Every row holding the absorbed id takes the survivor, and so does whatever
  is kept under it, on the merge's connection, so a failure rolls the merge back: `muted`, `followups`,
  `thread_summaries`, `draft_ahead`'s `t:` keys and `outbox.orig_thread_id`. A new table keyed on a thread id gets its
  lines in `rekey_thread`, beside `thread_stored`. A split doesn't split: mail left unconnected by a copy going, or
  by one stored again naming something else, keeps its one id.

## Drafts programs write

A program let write drafts ([MCP](mcp.md#writing-drafts)) saves them through `Drafting::save` like a composer, so each is
local first, pushed, refused while a send holds it and kept apart by version as any other is. What is its own:

- The change is recorded before the save (`mm_mcp::changes`, the `program_changes` table), and the save's idempotency key is
  `mcp:` and that change's number. So `drafts.idempotency_key` says which change first saved a draft, which makes it the
  program's, and `saved_by` whether the last save was still a program's. A composer's save has a key of its own, and the
  draft is the person's from then on. A save that fails takes its record back.
- It, or the person from Settings, deletes a draft with `Drafting::discard_as_seen`, which names the version it saw. One
  saved since then is left, as is one a send holds; the composer's own discard asks neither.
- That deletion is the undo of what a program did, offered for a day where the process changes mail. It is no entry of the
  Undo a person has for their own changes, so ⌘Z never takes back a program's, nor hides theirs behind one.
- A record holds no word of the draft: its subject is read from the draft itself while it is there. It is let go 30 days
  after the draft's last change, or once the draft has gone if that is later.

## Marks programs make

A program let mark messages ([MCP](mcp.md#marking-messages)) goes through `MailCommands::queue_flags`
(`mm_server::mcp_marks`): the rows change and the marks are queued in one block, shown at once, and the mailbox's worker
sends them as it sends a person's. What is its own:

- Each message is a row of `program_changes`, with its message key and only the flags this request changed, recorded before
  anything is marked. The messages of one account in one request share the first one's number (`origin`), which is the one
  line the person sees. Marking that fails takes its records back.
- Undo keeps nothing of its own: it is worked out from the mail as it is now. A flag still as the program left it is turned
  back, by the same command. One turned since, by anyone, is left, so undoing twice does nothing, and so is a message a
  move is taking away. With none left to turn back, Undo is refused and the line says they were marked again.
- As with drafts it is no entry of the person's Undo, and it is offered for a day.

## Moves programs make

A program let move messages ([MCP](mcp.md#archiving-and-moving-messages)) goes through `MailCommands::queue_moves`
(`mm_server::mcp_moves`): the messages leave the lists and their moves are queued in one block, and the mailbox's worker
makes them as it makes a person's. What is its own:

- The tools choose what may go: `mm_mcp::tools` takes nothing out of the Trash, Junk, Sent or Drafts and puts nothing in
  them, and names a folder only from the account's own list. `Folders::certain` gives that list, and says when nobody
  knows it rather than leave out a folder that holds no mail read here.
- Each message is a row of `program_changes`, recorded before anything moves, with its key, its Message-ID and the name of
  the folder it goes to, none where it is archived. Its move's request is `mcp:` and that row's number, so its command is
  found again by `command::idempotency_key`. One that somebody else moved meanwhile takes its record back, and those of
  its request are then listed under the next of them.
- Whether it can be undone is read from that command: not once its server refused it, an Undo took it back, or a later
  command moved the message. A move another client made isn't known here, and then Undo says the message couldn't be put
  back.
- Undo makes the entry a person's Undo would have kept (`MailCommands::reversal`) and reverses it with the same reversers
  (`Undo::reverse_apart`), with nothing taken from the stack or put on it. A move that hasn't gone is taken back with no
  server asked. Each message goes back alone, so some can be back while the rest are still to be asked for.
