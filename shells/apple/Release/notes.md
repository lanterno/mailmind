<!-- 0.4.0's news. At the release after 0.4.0, replace this heading and the news under it with that release's. -->
## What's new in MailMind 0.4.0

**Quicker, and steadier**

- A long list scrolls from end to end, with no **Load more**, and keeps its place as mail arrives above it.
- A message you file leaves the list at your click. Thousands filed at once, and their Undo, take seconds, not minutes.
- **Undo** says what it is doing when it takes a while, and why when it can't. ⌘Z undoes in the window you are in, and
  in a message's own window too.
- A conversation you are reading shows new replies as they come, and stays where you were.

**Reading**

- Newsletters and receipts show as their sender designed them, on a white sheet, whole even when they are wide.
- **Always for this sender** shows a sender's images from then on. Settings lists those senders, to stop any.
- Reply opens the answer you had started, after a restart too.
- Images held back leave no blank space in a message.

**The keyboard and the mouse**

- Drag messages onto a folder in the sidebar: it lights up, and they move there.
- The single keys (J, K, E, / and the rest) work wherever the keyboard is, under an Arabic or any other layout too.
- With **Keyboard navigation** on in System Settings, Tab reaches the app's buttons and shows where you are.
- ⌘-click marks a message without opening it, and Esc clears the marks.

**Keeping the Inbox small**

- Give a sender or a domain a **shelf life** in Curate's rules: its mail goes to the Trash once it is that old.
- **Feed** leaves out newsletters you archived, and **Paper trail** and Feed leave out the Trash and Junk.
- The snooze menu says when each choice brings the message back.

**Other programs, if you let them**

- **Settings › Programs** lets a program on this Mac read your mail, through the Model Context Protocol. It is off
  until you turn it on. You choose each program's accounts, and whether it may write drafts, mark messages or move
  them. It can never send. Settings shows what each one changed, with Undo.

The first time 0.4.0 opens, it updates your mail's database, and keeps a backup of the old one.

## Good to know if you are testing

- **The first time you open it**, macOS stops it: follow *The first time you open it* below, once.
- **Gmail** needs an App Password, not your Google password: Settings shows the steps and links the page that makes
  one. iCloud, Yahoo, AOL and Fastmail each need an app password of their own too.
- **Proton** needs Proton Mail Bridge installed and running on this Mac, which takes a paid Proton plan.
- **Outlook, Hotmail and Microsoft 365** aren't supported yet.
- **AI is off** until you turn it on in Settings › AI. It needs a key from the provider you choose, billed by them per
  use and separately from any ChatGPT or Claude subscription, or a model on this Mac.
- MailMind sends and checks mail only while it is open.

## Install

1. Download `MailMind-{{version}}.dmg` below and open it.
2. Drag **MailMind** onto **Applications**.
3. Open MailMind from Applications. The first time, macOS stops it: see below.

MailMind needs macOS 15 or later, on an Apple silicon or Intel Mac. Already have it? It updates itself: **MailMind ›
Check for Updates…**.

## The first time you open it

MailMind isn't signed with an Apple Developer ID yet, so macOS can't check who made it and won't open it until you say
so. You do this once:

1. Open MailMind. macOS says *"MailMind" Not Opened* (Apple could not verify it is free of malware). Click **Done**.
2. Open **System Settings › Privacy & Security**, scroll down to **Security**, and click **Open Anyway** beside
   *"MailMind" was blocked to protect your Mac*.
3. Click **Open Anyway** in the dialog that follows, and enter your login password or use Touch ID.

MailMind opens, and from then on it opens like any other app. If you prefer Terminal, this does the same:
`xattr -dr com.apple.quarantine /Applications/MailMind.app`

## If something goes wrong

Choose **Help › Copy Diagnostics** and paste what it copies into a message to whoever gave you MailMind, or use
**Help › Report a Problem** to open an issue on GitHub. MailMind's log is `mailmind.log` in
`~/Library/Application Support/io.github.lanterno.mailmind` (in Finder, **Go › Go to Folder…**), and it holds no
address, subject or password. If MailMind quits unexpectedly, macOS keeps a report in `~/Library/Logs/DiagnosticReports`
named MailMind and the date: send that too.

## Uninstall

Turn off **Open at login** in Settings › General if it is on, quit MailMind, and move it to the Trash. Then move
`~/Library/Application Support/io.github.lanterno.mailmind` to the Trash (your copy of the mail, its backups, settings
and log), and in **Keychain Access** delete each item named `mailmind` (your accounts' passwords, AI keys and the key
your mail was kept encrypted with). Your mail on its servers stays as it is. The
[README](https://github.com/lanterno/mailmind#uninstall-the-mac-app) has the steps in full.
