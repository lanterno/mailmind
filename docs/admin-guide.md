# The webmail, for its admin

This is for the customer's admin: the person who adds and removes their organisation's people. Our team installs the
webmail on a server of yours (or one we run for you) and hands you two things; everything after that is yours, with no
step of ours but two: confirming that many people removed at once are really gone, and a new token for the backups'
bucket should the server be lost (below).
[installing.md](installing.md) is how our team installs it.

Your install is three programs on one server: **Stalwart**, the mail server, at `mail.<your domain>`; **MailMind**, the
webmail your people read their mail in, at `https://webmail.<your domain>`; and Caddy, which holds their certificates.
People's mail apps (on a Mac, an iPhone, an Android phone) reach Stalwart directly, as any mail app does.

## What you keep

Our team hands you these once, when the install is done, and keeps no copy. Put both in your password manager.

- **Stalwart's admin password**, for `admin@<your domain>`, the account with Stalwart's built-in Admin role. It signs in
  to Stalwart's admin page and, like any person, to the webmail.
- **The install key**: 64 hex digits. MailMind seals everything it keeps with it, each person's database and the
  install's AI key among them, and the install's backups are encrypted under it: Stalwart's mail, accounts and settings
  as well as MailMind's data. Without it nothing can be restored from a backup, the mail included, and MailMind's data
  can't be opened on another server: the mail stays readable only on the server that runs now. Keep it apart from any
  backup.

The server holds the install key too (`deploy/install-key`, root's to read), so if you lose your copy while it runs,
copy it from there into your password manager again: it is the same key, and nothing is lost. If you lose both, your
copy and the server, nothing comes back: not MailMind's data, nor any backup, nor the mail in them, and your people's
accounts are made again from nothing. We keep no copy to fall back on. Once a quarter our team restores your latest
backup on a server of its own, to prove it can be, and asks you for the key for that alone; the server is deleted
afterwards, and the key with it.

## First: two-factor sign-in

Stalwart's admin page is at `https://mail.<your domain>/admin`. It is public, so you can reach it from anywhere without
us, and so can anyone else: its login is all that stands in front of it. **Before anything else**, sign in there as
`admin@<your domain>` and turn on two-factor authentication for that account, with an authenticator app. From then
on, Stalwart's sign-in asks for the app's six-digit code after the password, in its admin page and in the webmail alike.

Give the Admin role to anyone else only as you would hand them this password, and have each of them turn on
two-factor authentication too.

## Adding and removing people

People are added, disabled and removed in **Stalwart's admin page**, never in MailMind. MailMind reads Stalwart's list of
accounts and keeps up with it by itself.

- **Add someone:** make an account for them in Stalwart, at your domain, with a password, and tell them their address,
  that password and `https://webmail.<your domain>`. The first time they sign in, Stalwart asks whether **MailMind
  webmail** may read and send their mail: they press **Allow**. Nothing else is needed: their webmail is made then.
- **Stop someone for now:** disable their account in Stalwart. They are signed out of the webmail within a minute,
  their mail apps can no longer log in, and everything of theirs is kept. Enable the account again and they can sign
  in as before.
- **Remove someone:** delete their account in Stalwart. MailMind checks Stalwart's list as it starts and each night, at
  about 03:00 UTC, and takes someone missing from it twice, on two days, as removed: it signs them out and closes their
  webmail, then keeps what MailMind held of theirs (their settings, snippets and the like; their mail was Stalwart's,
  deleted with the account) for the **waiting period**, 30 days unless you set another, and deletes it after. An account
  made again is someone new to MailMind, even at the same address: they start with a new webmail.
- **Don't change a person's address** in Stalwart. MailMind binds each person's webmail to the address they first
  signed in with, and opens nothing for a sign-in that names another, so a renamed person can't sign in until their
  address is put back. Nothing is deleted meanwhile.
- **Removing many people at once:** if one night's list leaves out more than one in five of the people MailMind knows,
  it takes it for a fault, not a decision, and removes none of them, and our team is told. If you meant it, tell us,
  and we confirm it for the next two nights: as with anyone removed, it takes two nights' checks, and they are removed
  on the second.

## Your admin page in the webmail

Sign in to `https://webmail.<your domain>` with an account that has Stalwart's Admin role, and an **Admin** button shows
beside Sign out. Nobody else sees it, and MailMind answers its changes to nobody else. It shows each person Stalwart
lists, with whether their mail is open in the webmail, the room their mailbox has left and what they spent on AI today.
There you set:

- **Each person's daily AI limit**, in dollars: the most their AI may spend in a day. Empty, they get the install's
  limit, $15 a day. There is no limit across the install.
- **The install's AI key**: the Claude API key everyone's AI uses, which you get from your own account at Anthropic and
  pay for there. It is sealed on the server once kept and never shown again, here or anywhere; paste a new one to
  replace it, or take it out, which stops everyone's AI until another is kept. With no key, AI is off for everyone, and
  the rest of the webmail works the same. Each person still turns AI mode on for themselves, in Settings › AI.
- **The waiting period**: how many days the MailMind data of someone removed from Stalwart is kept before it is
  deleted, at least 7.

A role you give or take away in Stalwart shows in the webmail within a minute.

## On the server

What follows runs on the install's server, as root, in the folder our team installed from: a clone of MailMind's
repo, whose path we give you. On a server we run for you, ask us and we do it.

### How the install fares

```bash
sudo deploy/status.sh
```

says "All is well" or, in a sentence each, what needs looking at: the disk filling up, a certificate that wasn't
renewed, Stalwart, Caddy or MailMind not answering, people whose mail isn't syncing, a nightly backup that didn't
finish, a night's look at Stalwart's accounts that was refused, and the like. It ends with 0 when all is well, 2 when
something needs looking at, and 1 when it couldn't look. Our team hears of the same within five minutes, so you need
not run it to be safe; it is there for when you wonder.

Each night, at about 03:15 UTC, the install backs itself up to a bucket of ours on Cloudflare R2: Stalwart's mail,
accounts and settings and MailMind's data, encrypted under the install key, so we can't read any of it. Stalwart stops
while it is copied, a few minutes on most nights and longer the first: mail from other servers waits and comes in
after, and mail apps connect again.
The last 14 days, 8 weeks and 12 months are kept.

### Updating

Each release's notes give the image's digest (`ghcr.io/lanterno/mailmind-server@sha256:…`). Put it in
`deploy/.env` as `MAILMIND_IMAGE`, then:

```bash
git pull
sudo deploy/install.sh
```

The update backs the install up first, and stops if it can't; tries the new version's changes to each person's
database on a copy, and stops if they fail, with the version before still running; starts the new version, and goes
back to the one before if it doesn't come up within two minutes. It ends with 0 when updated, 4 when it went back and
the version before runs again (tell us), and 1 when it failed: what it printed says why, and, if the version before
didn't come up either, how to restore the backup it just took (below).

**Everyone is signed in again after an update.** MailMind keeps who is signed in only in its memory, never on disk, so
no sign-in can be taken from the server's files. The cost: whenever MailMind restarts, after an update or the server
restarting, everyone is signed out, and the webmail sends each person to sign in again the next time they act, then
back to where they were. Their mail, settings and drafts are all kept. Tell your people before an update. Otherwise a
sign-in lasts until it goes 12 hours unused or 14 days old, or until the person signs out.

### Restoring from a backup

When the server is lost, or what it holds is broken, the install comes back from its last backup, onto a new server or
onto this one. Whatever came after that backup, mail included, is not in it. You need, in a clone of the repo
(`git clone https://github.com/lanterno/mailmind.git`):

- `deploy/.env`, the install's names, as the server had them (our team has a copy, which holds no secret);
- `deploy/backup.env`, where the backups are: on a lost server it is lost too, and we make you a new one, as the
  bucket is ours;
- your copy of the install key at `deploy/install-key`, owned by user 10001 and readable by it alone
  (`sudo chown 10001 deploy/install-key && sudo chmod 0400 deploy/install-key`);
- on a lost server, `deploy/monitor.env`, which our team makes you again (it says where the watch reports to us):
  without it the restore still runs, but nothing watches the install until it is there and `sudo deploy/install.sh`
  has run once more.

On a new server, first point the names in DNS (`mail.`, `webmail.` and the rest) at it. On this server, first delete
what is there, which deletes everything since the backup: `(cd deploy && sudo docker compose down --volumes)`. Then:

```bash
sudo deploy/restore.sh
```

It restores the latest backup (or the one whose id you name after it), checks each person's database before anything
starts, and puts this server's addresses on Stalwart's allowed list in place of the old server's, so Stalwart never
bans the address every person's webmail reaches it from. Then it starts everything, switches the nightly backup on
again (and the watch, once `deploy/monitor.env` is there), and keeps the version that runs as the one the next update
goes back to. It ends with 0 when restored, 1 when something it needs is missing or a step failed, and 2 when it
refuses because the install's data is still there. Everyone signs in again.

## What a person sees

At `https://webmail.<your domain>` they are sent to Stalwart's sign-in page at `mail.<your domain>`, where they sign in
with their full address and password (and their two-factor code, if they turned it on). MailMind never sees the
password: Stalwart sends them back to the webmail signed in. The first time, their webmail is made there and then, their
mailbox added to it and its first sync started: their inbox fills in over the first minutes, and they can read and
write as it does.

Right after the install, Stalwart may not yet have the certificate for `mail.<your domain>` that MailMind's connection to
its mail needs (Let's Encrypt usually issues it within minutes; our team waits for it before handing the install
over). Until it comes, people can sign in, but their inbox stays empty and the folder list says their account **can’t
connect**. MailMind keeps trying, and their mail comes in by itself once the certificate is there: nobody needs to do
anything. If it lasts more than an hour, tell us.
