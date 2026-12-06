# The webmail, for its admin

This is for the customer's admin: the person who adds and removes their organisation's people. Our team installs the
webmail on a server of yours (or one we run for you) and hands you two things; everything after that is yours, with no
step of ours but one: confirming that many people removed at once are really gone (below).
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
  that password and `https://webmail.<your domain>`. Nothing else is needed: their webmail is made the first time they
  sign in.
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

## After an update or a restart, everyone signs in again

MailMind keeps who is signed in only in its memory, never on disk, so no sign-in can be taken from the server's files.
The cost: whenever MailMind restarts, after an update of ours or the server restarting, everyone is signed out, and the
webmail sends each person to sign in again the next time they act, then back to where they were. Their mail, settings
and drafts are all kept. Otherwise a sign-in lasts until it goes 12 hours unused or 14 days old, or until the person
signs out.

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
