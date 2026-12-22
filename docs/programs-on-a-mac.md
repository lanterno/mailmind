# Trying programs in the Mac app

What to look at on a Mac before a release that changes [mail for other programs](mcp.md): the app as a person has it, with
a program asking it over `/mcp`. It takes a Mac with Apple silicon, a screen somebody (or an agent) can click on, and no Xcode.

All of it runs on the demo's fictional mail: three made-up accounts on servers the demo starts itself, in a folder that goes
when it ends. **Never try this on a person's own mail**, and leave a MailMind they have open alone: the demo keeps
apart from it, but for the port, which check 3 is about.

## Get the app

CI builds the app on every change to the clients and keeps its `.dmg` for three days, signed with a key made for the check.
From a clone of this repository, with [uv](https://docs.astral.sh/uv/) and a signed-in `gh`:

```bash
run=$(gh run list --workflow clients.yml --branch main --status success --limit 1 --json databaseId --jq '.[0].databaseId')
gh run download "$run" --name mac-release-check --dir /tmp/mailmind-check
mkdir -p /tmp/mailmind-check/mnt
hdiutil attach -nobrowse -readonly -mountpoint /tmp/mailmind-check/mnt /tmp/mailmind-check/MailMind-*.dmg
uv run python shells/apple/Measure/demo_home.py /tmp/mailmind-check/mnt/MailMind.app/Contents/MacOS/MailMind
```

Where the `.dmg` is gone, `just apple demo` builds the app and opens the same thing; that needs Xcode, XcodeGen and Rust.
Quit the app to end it, then `hdiutil detach /tmp/mailmind-check/mnt`.

Its mail servers do what is typed in that terminal as it runs: `mail` or `mail 3000` has mail come, `reply` a message
in the lunch conversation, and `silent`, `refusing` and `answering` say how they take a move or a mark. An agent can
start it with `tail -f /tmp/mailmind-check/lines |` before the last command, and add a line to that file.

## Ask as a program does

Once check 2 has put a token on the pasteboard, in another terminal:

```bash
umask 077
printf 'Authorization: Bearer %s' "$(pbpaste)" > /tmp/mailmind-check/token
ask() {  # ask TOOL 'ITS ARGUMENTS, AS JSON'
  curl -sS http://127.0.0.1:8722/mcp -H @/tmp/mailmind-check/token -H 'Content-Type: application/json' \
    -H 'Accept: application/json, text/event-stream' -H 'MCP-Protocol-Version: 2025-11-25' \
    -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"$1\",\"arguments\":$2}}" |
    python3 -c 'import json,sys; a=json.load(sys.stdin); r=a.get("result",a); print(json.dumps(r.get("structuredContent",r), indent=1))'
}
tools() {  # the tools it is offered
  curl -sS http://127.0.0.1:8722/mcp -H @/tmp/mailmind-check/token -H 'Content-Type: application/json' \
    -H 'Accept: application/json, text/event-stream' -H 'MCP-Protocol-Version: 2025-11-25' \
    -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' |
    python3 -c 'import json,sys; print(*[t["name"] for t in json.load(sys.stdin)["result"]["tools"]], sep="\n")'
}
ask search_mail '{"query": "in:INBOX account:ada@example.test"}'   # a message's number is its "message"
```

## The checks

Do them in order, each in the app that is open from the one before. For each, say whether it did what is written here, with a
picture of the window where it didn't. Look at each place in light and in dark, for words cut off, controls on top of
one another, and anything that can't be reached by scrolling or with the keyboard.

### The place and its form

1. **Off until it is turned on.** Settings › Programs shows “Let programs read your mail” off, and `ask` is refused a
   connection. Turn it on: it says where programs are answered, and Copy Address copies `http://127.0.0.1:8722/mcp`.
2. **Adding a program.** Add a Program…: `Add` stays off until there is a name and an account. Escape, typing in the
   name, closes it; open it again. A name like `My Agent` is refused in words, in the form. The whole form, its buttons
   too, is on the screen at the window's smallest height. Add `my-agent` for Ada's account and Bea's, not Cy's, with
   nothing else ticked. The token isn't shown anywhere; Copy Token copies it.
3. **The port.** Turn programs off and run `python3 -m http.server 8722 --bind 127.0.0.1`, then turn them on. Settings says that another
   program has the port. Stop that server: within ten seconds it says programs are answered, with nothing clicked. Then
   change the port to 8733 and back.
4. **What it is offered.** `tools` lists `list_accounts`, `search_mail`, `read_message`, `read_conversation` and
   `new_mail`, and no other. `ask list_accounts '{}'` names Ada and Bea, not Cy. With Settings › Programs left open,
   `my-agent`'s line says “Last asked just now” within half a minute.
5. **The three switches.** Turn on “write drafts”: `tools` now has `write_draft` and `delete_draft` as well. “Mark
   messages” adds `mark_messages`; “archive and move messages” adds `list_folders`, `archive_messages` and
   `move_messages`. Turn each off and on once: its tools go and come back. Leave all three on.

### Drafts

6. **It writes one.** `ask write_draft '{"account": "ada@example.test", "to": ["dee@example.test"], "subject": "Hello", "text": "Are you free?"}'`.
   With Ada's Drafts and Settings › Programs both open, it shows in Drafts and as “Draft: Hello” in the list within a few
   seconds, with nothing clicked. Nothing was sent: Ada's Sent has no such message.
7. **The person deletes it.** Delete Draft, in that list: it goes from both places.
8. **Once theirs, it stays.** Have it write another, open that one from Drafts, change a word and save it. The list says they have changed
   it since, with no button, and `ask delete_draft '{"draft": N}'` is refused.

### Marks

9. **It marks several.** With the numbers of three unread messages in Ada's Inbox:
   `ask mark_messages '{"messages": [A, B, C], "read": true, "starred": true}'`. The open Inbox shows all three read and starred without
   being clicked, and the unread count drops by three. The list has one line for the three.
10. **The person undoes it.** Mark one of them unstarred by hand first, then Undo in the list. The other two are unread and
    without a star again. The one marked by hand keeps no star, and is unread. Have the program star one of the three
    again: that is a line of its own, and the first line's Undo doesn't come back.

### Archive and move

11. **It archives.** `ask archive_messages '{"messages": [A, B]}'` with two from Ada's Inbox. They leave the open Inbox at
    once and are in her Archive. The list says “Archived 2 messages”.
12. **The person undoes it.** With Archive open, Undo: both leave it and are back in the Inbox. Nothing says they are new
    mail, neither “2 new — open the Inbox” nor a notification.
13. **It moves one to a folder.** `ask list_folders '{"account": "bea@example.test"}'` has Clients, and has no Trash, Junk, Sent or
    Drafts. Move Bea's “Contract draft v2” there with the `folder` it gave. The list says “Moved to Clients: Contract draft v2”.
    Open that message in Clients and read it. Then Undo.
14. **One moved again since.** Have it archive a message, then move that message to the Trash by hand. The list says so and has no Undo.
15. **What it can't do.** `move_messages` to `Trash` is refused in words. So are 51 messages at once. Open Ada's Trash, so
    MailMind reads it, and have the program archive what `in:Trash` finds: it comes back under `not_moved` and stays.
    So do the numbers from 1 to 20 that no search gives it, some of them Cy's.

### What is the person's stays theirs

16. **⌘Z is theirs alone.** Archive a message by hand, have the program archive another, then press ⌘Z in the list of
    mail. The one archived by hand is back, the program's isn't. ⌘Z again doesn't bring the program's back either.
17. **While they read.** With a message open, have the program archive that one, and then mark it. The window doesn't
    show an error or go blank, and the keys still work.
18. **Removing it.** Remove…, and confirm: `ask` is now answered 401, and the list of what it changed is still there.
19. **Closing.** Add it again, then quit the app while `ask` runs in a loop. The app quits at once, and nothing answers on 8722.

The tests hold what needs a server that fails or a day to pass: a mail server that can't be reached or refuses a move, the 200
changes an hour, the end of the day for an undo, and mail in Gmail's labels (`mcp_door.rs`, `changes.rs`, `mcp.rs`).

## What to hand back

A list of the checks by number, each passed, failed or not tried, and for each that failed: what was done, what was expected, what
happened, the picture, and the app's version and the Mac's macOS. Send no token.
