# Mail for other programs: MCP

Other programs read the mail MailMind reads through a [Model Context Protocol](https://modelcontextprotocol.io) server:
every account in it, whatever mail server each is on. It is part of the client, not of our mail server, so it can reach
all of them, and its tools are one crate, `mm-mcp`, so they are the same in every client that offers them: the Mac app and
`mailmind-server` today; [#119](https://github.com/lanterno/mailmind/issues/119) lists the rest.

It only reads, unless you let a program do more, one program at a time: write drafts, mark messages read and starred, or
archive and move them. No tool sends anything, or deletes any mail but a draft the program wrote itself, and reading a
message doesn't mark it read.

## Connecting a program

### To the Mac app

In Settings › Programs, turn on **Let programs read your mail**, then **Add a Program…**: give it a name, choose the
accounts it may read and whether their Trash is synced for it too ([below](#following-new-mail)), and copy its token,
which is shown to no one again. **Let … write drafts**, **Let … mark messages read or starred** and **Let … archive and
move messages** beside its name let it do those too ([below](#writing-drafts)). Point the program at the address shown there, `http://127.0.0.1:8722/mcp` unless you
choose another port (Streamable HTTP), with the header `Authorization: Bearer <token>`. Remove one there, and its token
opens nothing from then on.

Programs are answered while the app is open. It is off until you turn it on, and then the app opens it again each time it
starts. Where another program has the port then, or as you turn it on, the app tries it again every few seconds and
Settings says so. Changing to a port another program has is refused, and the one you had stays.

### To `mailmind-server`

1. Run the server in the background (`mailmind-server mcp serve`, [below](#in-the-background)), or run the one that
   serves the page with `MAILMIND_MCP=1`. Without it that one's path is one no route answers.
2. Give the program a token, for the accounts it may read:

   ```bash
   mailmind-server mcp add watcher --account me@example.test --trash --to ~/.config/watcher/mailmind.token
   mailmind-server mcp list             # each program, its accounts, and when it last asked
   mailmind-server mcp revoke watcher   # its token opens nothing from then on
   mailmind-server mcp allow watcher drafts      # it may write drafts (as `add --drafts`); `disallow` stops it
   mailmind-server mcp allow watcher marks       # it may mark messages (as `add --marks`); `disallow` stops it
   mailmind-server mcp allow watcher moves       # it may archive and move them (as `add --moves`); `disallow` stops it
   mailmind-server mcp changes          # what programs changed in the last 30 days
   ```

   The token is written to a new file only you can read, and is shown nowhere else. `mcp` finds the database and its key
   as the server does (`MAILMIND_HOME`, the Keychain or `MAILMIND_DB_KEY`), and the running server needs no restart.
   `--trash` has MailMind sync the Trash of those accounts too (below).
3. Point the program at `http://127.0.0.1:8721/mcp` (Streamable HTTP) with the header `Authorization: Bearer <token>`.

### In the background

`mailmind-server mcp serve [PORT]` is MailMind with nobody at it: it keeps the mail synced, hears of new mail as it
arrives, and answers `/mcp` on this machine alone, on port 8721 unless another is named. There is no page, and no route
of the page's: only `/healthz` beside `/mcp`, for whatever watches that it is up. It runs until it is told to stop, and
it needs no `MAILMIND_MCP`.

It asks a mail server for no change, whatever `MAILMIND_PROFILE` says: it sends nothing, files nothing, marks nothing
read, offers no program the tools that change something, whatever it was allowed, and runs no expiry rule, filter or AI.
So give it a data directory of its own (`MAILMIND_HOME`) where you also use an app: over one they shared, new mail it
stored first would never meet your filters.

With no page to add an account on, write each in that directory's `mailmind.config.json` by hand, with where its password
is: `{"op": "op://Vault/Item/Field"}` for 1Password, `{"env": "VAR_NAME"}`, or on a Mac `{"keychain": …}`. The README's
[Configuring accounts](../README.md#configuring-accounts) has examples. The database's key is the one the server always
uses: the Keychain's on a Mac, and elsewhere `MAILMIND_DB_KEY`.

```bash
mkdir -p ~/.local/share/mailmind-programs
export MAILMIND_HOME=~/.local/share/mailmind-programs
$EDITOR $MAILMIND_HOME/mailmind.config.json
mailmind-server mcp serve            # the first start makes the database; then `mcp add`, with the same variables
```

## The tools

| Tool | What it gives |
| --- | --- |
| `list_accounts` | The accounts this token reads, and when each one's Inbox and Trash were last read from its server |
| `search_mail` | Stored mail by the search box's own grammar, a page at a time |
| `read_message` | One message: its text, who it went to and the files it carries, its body fetched if MailMind has none yet |
| `read_conversation` | A conversation's messages across folders, oldest first |
| `new_mail` | What came since a cursor, in every folder, oldest first |
| `write_draft` | Saves a new draft, a reply to a message, or a draft it wrote before, replaced whole |
| `delete_draft` | Deletes a draft it wrote |
| `mark_messages` | Marks up to 50 messages read or unread, starred or not |
| `list_folders` | An account's folders that mail can be moved to |
| `archive_messages` | Archives up to 50 messages |
| `move_messages` | Moves up to 50 messages of one account to one of those folders |

The last six are only for programs you let use them, and all but `list_folders` change something. A program is shown
those it was let use and no others, and none of them by a MailMind that only reads.

A message's number is its key (`message_identity.key`): the same in every answer, and after the message is moved. What a
sender wrote, the subject and their own name included, is under `untrusted` and nowhere else in an answer. A program that hands it to
a model should say that it is data. A message's text can hold words its HTML hid from a reader: MailMind doesn't work out a
style sheet to leave them out.

### Following new mail

Call `new_mail` with no cursor once, keep the `cursor` it answers, and give it the next time. MailMind keeps nothing of
where a program is.

- **Deal with the messages, then keep the cursor.** A program that stops between the two is told them again, and a
  message may be told twice for other reasons too, so remember the numbers already dealt with.
- **Call again at once while `more` is true.**
- **Give `since` on every call,** unless a message with a wrong date matters more to you than old mail told again.
  Mail MailMind only now reads (an account added, a folder opened for the first time) is new to it however old it is, and
  `since` leaves the old out. It goes by the `Date` a message gives itself, the only date MailMind keeps, so new mail that
  says it is older than that day is left out too, for good. A message with no date is told.
- **A cursor can be lost,** and the answer then says `cursor_lost`. It starts again from `since`, telling what it told
  before too, and without `since` what came in between isn't told. That happens when the database was replaced, when the
  account of the last message it passed was removed or switched off, and when that message was deleted for good and
  forgotten, 30 days on, with none after it.
- **Look at each account's times.** `inbox_synced_at` and `trash_synced_at` say how fresh an answer can be: no mail and
  a time hours old is a server not reached, not a quiet day.

Mail somebody deletes on their phone before MailMind's next round was never in the Inbox MailMind read. A program that
must hear of it needs `--trash`: those accounts' Trash is then synced each round, whatever `MAILMIND_WARM_FOLDERS` says,
and their mail comes with `folder_role` `trash`. Mail deleted for good in between, or filed elsewhere by a rule on its
server, is told only once its folder is read: within 30 days it is told under its own number, and later as a new message. At most
2,000 messages passed while they were in no folder are remembered so, the newest.

### Writing drafts

A program let write drafts can save one in the accounts it reads, and nothing it does sends it: a draft waits in Drafts,
there and on the mail server, until you send it yourself. Read it first, its addresses too. A program's model may have
followed words it found in your mail, and a draft is where that would show.

- **A draft is text.** It has To and Cc, each an address alone, so a name can't say it goes to somebody else. There is
  no Bcc, which you could miss, and no attachment. Your signature goes under what the program wrote, and under that a
  reply quotes the message it answers. A reply goes to the message's Reply-To or sender, under its subject, unless the
  program names others.
- **Its own drafts alone.** It changes or deletes only drafts it wrote, and not those of another program or yours. Once
  you save one in a composer, it is yours, and the program can't touch it.
- **You see each one.** Settings › Programs lists the drafts programs wrote in the last 30 days, the newest 100, and how
  each stands. For a day after it was last written, one you haven't changed can be deleted from there. It is a list of
  its own: ⌘Z and the app's Undo take back what you did, never what a program did.
- **200 changes an hour** for each program, each save or deletion one. Past that it is refused until an hour has gone.

Every program starts without this, and those let in before it existed stay so. Taking it back works from the program's
next request, and leaves the drafts it wrote where they are.

### Marking messages

A program let mark messages can mark any in the accounts it reads as read or unread, starred or not. It shows in your own
mail at once, and on your other devices once the mail server has it. A message marked read no longer stands out as new,
and a program's model may have followed words it found in your mail, so let one do this only if you would look at its list.

- **Nothing else changes.** The message stays where it is. One already as the program asked is left alone and isn't
  listed, and one in an account it doesn't read is answered as one that isn't there.
- **You can undo it for a day,** in Settings › Programs, where the messages of one account that a request marked are one
  line. Undo puts back only what is still as the program left it: what you marked again since stays as you have it, and
  a message moved since is marked back where it is now. What was undone, or marked again by a later request, is no
  longer that line's to undo, however the message is marked after. ⌘Z never does it, as with drafts.
- **The same 200 changes an hour,** drafts and marks together, and each message marked is one. A request that
  would pass it is refused whole, with nothing marked.

Every program starts without this too, and one let write drafts isn't let mark anything by that.

### Archiving and moving messages

A program let move messages can archive those in the accounts it reads, and move them to a folder of their account that is
there already (with Proton a label is one, as in the app's own Move). They leave the folder they were in at once, and your other devices show it once the mail server has it. This is
the most a program can do to your mail: a message it files is one you may not see. Let one do it only if you would look at
its list.

- **Never to the Trash or Junk,** and never out of them, or out of Sent or Drafts. It can't delete mail, empty a
  folder, or make, rename or delete one.
- **Archiving is your own Archive.** A message goes to the account's Archive folder, and in Gmail out of the Inbox. Where
  an account has no such folder, it is refused, and the program can name another.
- **A message in several folders** is moved out of the Inbox if it is there, else out of the one MailMind read it in last. One you
  are moving yourself is left to you.
- **You can undo it for a day,** in Settings › Programs, where the messages of one account that a request filed are one
  line. Undo puts each back where it was, but not one that was moved again since. Where the mail server can't be reached,
  nothing is put back and you can try again. ⌘Z never does it, as with drafts.
- **A move its mail server refuses** waits in the tray as yours does, with the message back where it was.
- **The same 200 changes an hour,** each message one.

Every program starts without this too, and neither of the others gives it.

## The protocol

`mm_mcp::protocol` answers the version `2026-07-28`, which has no session or handshake, and `2025-11-25` and `2025-06-18`, which
start with `initialize`. Each POST carries one JSON-RPC message and gets one JSON answer: there are no streams, sessions,
batches, prompts or resources. What a tool can't do is a result with `isError`, in words a model can act on; a request
that isn't well made is a JSON-RPC error.

## How it is built

`mm-mcp` holds the tools, the cursor (`arrivals`), the consumers and the protocol, over ports, and knows no HTTP and no
SQL. It isn't a bounded context: it has no rules about mail, and asks the contexts through `mm-server`. `mm_store::mcp`
answers its ports from the database: consumers are the `mcp_consumers` document, and each call a row of `audit_events`'s
`mcp` trail, kept 30 days, naming the program and the tool and never what was asked. A draft is saved as the composer's are,
by `mm_compose`'s `Drafting` (`mm_server::mcp_drafts`), and what programs changed is `mm_mcp::changes`, over the
`program_changes` table ([how](writes-and-undo.md#drafts-programs-write)). Marks go through the mailbox's own commands
(`mm_server::mcp_marks`, [how](writes-and-undo.md#marks-programs-make)), and so do moves
(`mm_server::mcp_moves`, [how](writes-and-undo.md#moves-programs-make)). The part each folder plays is
learned from its server by the first round that warms it (`Folders::learn`), since no page need ever be open.
`mm_server::mcp_wiring` binds it, `mcp_door` is the HTTP, and `mcp_command` the `mcp` command. `programs` is the port
the Mac app's process opens for programs alone, and who its person lets in (`Mode::Hosted`, `/api/programs` and the
routes beside it): whether it is on, and at which port, is the `mcp_door` document (`mm_mcp::door`). How a request is
let in is in [the security model](security.md#programs-that-read-mail-mcp).

`new_mail` reads `message_identity` in the order its keys were given, which is the order MailMind met each message, so without
`since` a late or wrong `Date` hides nothing. A cursor holds the last key passed, a witness of that key (so another
database's cursor is known for one), and the keys of messages whose rows weren't there yet. Unlike the page's lists it tells of mail a
move is still taking away (`pending_removal`): a program asks what came, not what is left.
