# Installing the webmail for a customer

The webmail is sold as a service, but each customer gets an install of its own, and our team sets it up: on the
customer's server for most, on a machine we run for a customer we host. An install is three programs on one Linux
server, as [deploy/compose.yaml](../deploy/compose.yaml) runs them:

- **Stalwart**, the mail server: it sends and receives the customer's mail and holds its people's accounts. The
  customer's admin adds and removes people in its admin page, with no step of ours but confirming that many removed
  at once are really gone ([below](#when-many-people-are-removed-at-once)).
- **MailMind**, the webmail its people read that mail in: `mailmind-server` and its page, in the image
  [deploy/Dockerfile](../deploy/Dockerfile) builds.
- **Caddy**, which holds the certificates for the install's HTTPS names and passes each to the program it is for.

The Mac, iPhone and Android apps reach Stalwart directly, as any mail app does.

The webmail answers at `https://webmail.<customer's domain>`, where each person signs in through Stalwart (below), and
the customer's admin adds and removes people in Stalwart alone ([admin-guide.md](admin-guide.md), theirs to read).
[Security](security.md#networked-use) says what the internet reaches, and what it doesn't.

## What the server needs

- Linux on x86-64 or ARM64, with [Docker Engine](https://docs.docker.com/engine/install/) and its compose plugin.
- Five names in DNS, each with an A record (and AAAA, when the server has IPv6) pointing at the server before the
  install, so that Let's Encrypt can reach it: `webmail.`, `mail.`, `autoconfig.`, `autodiscover.` and `mta-sts.`,
  each followed by the customer's domain. The domain's own records (MX, SPF, DKIM, DMARC) are listed in Stalwart's
  admin page once it is installed, under the domain.
- Ports 25, 80, 443, 465 and 993 open to the internet, and nothing else: Caddy holds 80 and 443, Stalwart 25 (mail
  from other servers), 465 (sending) and 993 (IMAP). Every other port the install listens on is on the server's
  loopback alone.
- Port 25 open outward too, for the mail that leaves: many cloud providers block it until asked. Where it stays shut,
  or the server's address is too new for others to trust, the mail leaves through a relay instead ([below](#a-relay)).

## Install

```bash
git clone https://github.com/lanterno/mailmind.git && cd mailmind
cp deploy/.env.example deploy/.env      # then fill it in
sudo deploy/install.sh
```

Write `deploy/backup.env` and `deploy/monitor.env` before the script runs ([Backups](#backups),
[Monitoring](#monitoring)): it switches the nightly backup and the watch on once they are there.

`deploy/.env` is the install's own, never committed; [.env.example](../deploy/.env.example) says what each name is:

| Name | What it is |
| --- | --- |
| `MAIL_DOMAIN` | The customer's mail domain: people's addresses end `@` it. |
| `MAIL_NAME` | Stalwart's name, `mail.<domain>` when left out: IMAP's and SMTP's, its admin page's and its sign-in's. |
| `WEBMAIL_NAME` | The webmail's name, `webmail.<domain>` when left out. |
| `ACME_EMAIL` | Let's Encrypt's contact for the install's certificates: ours, for the expiry notices. |
| `MAILMIND_IMAGE` | Optional: the webmail's image, by the digest its release's notes give (`…@sha256:…`; an update refuses a tag); left out, the repo is built as it stands. |
| `RELAY_HOST` | Optional: the relay mail for other servers leaves through ([below](#a-relay)); left out, it goes straight to each address's own server. |
| `RELAY_PORT` | Optional: the relay's port, 587 when left out: TLS from the first byte on 465, STARTTLS on any other. |
| `RELAY_USER` | With a relay: who Stalwart signs in to it as. Its password never goes in `.env`. |
| `STALWART_ACME` | Optional, `on` (the default) or `off`: Let's Encrypt's certificate for IMAP and SMTP. CI sets it off. |
| `CADDYFILE` | Optional: the Caddyfile Caddy runs, `./Caddyfile` by default. CI names `./ci/Caddyfile.internal`. |
| `STALWART_PROVISION_PORT` | Optional: the loopback port Stalwart answers on while the install provisions it (18080). |
| `MAILMIND_MAIL_HOST` | Optional: where the webmail reaches each person's IMAP and SMTP, `MAIL_NAME` when left out. CI names `127.0.0.1`. |
| `MAILMIND_MAIL_IMAP_PORT` | Optional: its IMAP port, implicit TLS, 993 when left out. |
| `MAILMIND_MAIL_SMTP_PORT` | Optional: its submission port, implicit TLS, 465 when left out. |

Once the script is done, and after each update, keep a copy of `deploy/.env` in our records for the install, beside
its bucket's and its healthchecks.io checks' names: it holds no secret, and a restore onto a new server needs it as
the server had it (its names, its mail host and ports, and the image it ran by its digest).

The script asks for a name `.env` lacks and writes it there. The mail host and its ports it never asks for: a missing
one takes its default, written to `.env` so what the webmail reaches is there to read. With `INSTALL_NONINTERACTIVE=1`
it asks nothing: the two names with a default take it, and any other missing one stops it, as any missing name does when there is no terminal.
It ends with 0 when the install is ready, 1 when something it needs is missing or failed, 2 when it refuses (below),
and 3 when everything runs but a certificate is missing, the mail server's from Let's Encrypt or Caddy's for the
webmail's name: it says how to look into it.

A first install sets Stalwart up without its setup wizard:

1. The **install key**, made once (`deploy/install-key`, 64 hex digits, readable by MailMind's user alone). MailMind
   seals every secret it keeps with it, its database key first ([security](security.md)). **Hand a copy of the key to
   the customer's admin, for their password manager, and keep none of our own.** The install's backups are encrypted
   under it, Stalwart's mail and accounts as well as MailMind's data: without it nothing can be restored from a backup,
   the mail included, and MailMind's data can't be opened on another server. The mail stays readable only on the
   server that runs now.
2. Stalwart is provisioned (`deploy/stalwart/provision.sh`): the customer's domain, its admin with Stalwart's built-in
   Admin role, an Archive folder in each mailbox, message headers in its search index (it leaves them out, and a
   message is looked up by its Message-ID), MailMind's OAuth client, a read-only API key for MailMind, and its
   listeners as the install runs them. Its admin page, which Stalwart downloads as it starts, is pinned to the one made
   for the version `compose.yaml` pins (`ADMIN_PAGE`). Its limits on what it takes in (5 connections a second from an
   address, 25 messages an hour from a domain to a person) are kept to mail from other servers: the webmail sends
   everyone's from one address, and colleagues may write to one person more often than that. With a relay in `.env`, it is set too.
   The addresses the webmail reaches IMAP and SMTP from (loopback, the server's own, and those `MAILMIND_MAIL_HOST`
   resolves to) go on Stalwart's allowed list: every person's mail comes from them, so Stalwart's ban on an address
   with too many failed logins must never fall on them.
   The API key and the OAuth client's secret go straight into MailMind's sealed store (`mailmind-server seal`), never
   into a file.
3. Everything starts as `compose.yaml` runs it, and the script waits for Let's Encrypt's certificate on the mail
   server's IMAP, ten minutes at most, then for Caddy's on the webmail's name, a minute at most.
4. It shows the customer's admin's address (`admin@<domain>`) and password, **once**: give them to the customer's admin,
   with the install key and [admin-guide.md](admin-guide.md).

The provisioning signs in to Stalwart as a **recovery admin**, which lives only as long as the provisioning does. Its
password is made for the install, and reaches only a Stalwart started for that alone (the `stalwart-provision`
service, bridged, with only its port published on the server's loopback), through `deploy/stalwart-recovery.env`.
Once done the script removes that service and that file, however it ended, and stops unless no container's environment
still names the recovery admin. The Stalwart that runs never has it.

Then, **before anything else**, the customer's admin signs in to Stalwart's admin page, `https://mail.<domain>/admin`,
and turns on two-factor sign-in: the page is public, so the customer's admin reaches it without us. The domain's DNS
records are listed there, under the domain. Add its MX, SPF, DKIM and DMARC records, and **leave out its CAA record**:
it lets only Stalwart's own account at Let's Encrypt ask for certificates under the domain, and Caddy, which has an
account of its own, could then renew none of the HTTPS names'. Leave out its TLSA records too, unless the domain is
signed with DNSSEC and something keeps them in step with each new certificate.

### A relay

Stalwart sends mail in one of two ways, and an install can change from one to the other at any time:

- **Straight to each address's own server**, on port 25, as it does when `.env` names no relay. It needs port 25 open
  outward, a reverse DNS record that names the server `mail.<domain>`, and an address other servers trust.
- **Through a relay**, a sending service that takes the mail signed in, on a port no provider shuts, and delivers it
  from addresses of its own that others trust already. The relay sees each message it passes on, and may cap how many a
  day.

Only mail for other servers goes through the relay: mail between the install's own people stays on the server, and mail
from other servers still comes in on port 25, which a relay changes nothing about.

To use one, make an account with it, and prove to it that the customer's domain is ours to send for: it gives DNS
records of its own to add (its DKIM key, often a name for bounces, and what to add to the domain's one SPF record).
Then set `RELAY_HOST`, `RELAY_PORT` and `RELAY_USER` in `deploy/.env`: before the first install, or on an install that
runs, followed by

```bash
sudo deploy/relay.sh
```

`install.sh` and `relay.sh` ask for the relay's password at the terminal, or read it from a file named by its whole path
(`sudo RELAY_PASSWORD_FILE=/root/relay-password deploy/relay.sh`); it is never written to `.env`. Stalwart keeps it in
its own store, so a backup holds it, encrypted, and a restore brings the relay back. Both first ask the relay whether it
answers this server with a certificate for its name, and change nothing if it doesn't. `relay.sh` then stops Stalwart
for a few seconds, sets the relay through the provisioning Stalwart in its recovery mode, as a restore does, and starts
it again; a backup that is running is left to finish first. Run it again when the password changes. With `RELAY_HOST`
taken out of `.env`, it has Stalwart send straight to each address's own server again. An update leaves the relay as it
is.

Stalwart hands the relay its password only over TLS and to the relay's own certificate, at every try. Its settings for
other servers are looser: they go on in the clear where the other end offers no TLS, and take any certificate at a
second try, which suits a message and not a password, so `provision.sh relay` gives the relay settings of its own.

### An install made before #97

An install made with #96's `install.sh` ran Stalwart's wizard and published its ports, 443 and 587 among them,
through Docker. It is set up again from scratch rather than changed: none is in production. `install.sh` refuses it
(exit 2), as it refuses any Stalwart whose volume holds no mark of a finished install. Once you have made sure it holds
no mail or account anyone needs, in `deploy/`:

```bash
docker compose --profile provision down --volumes
sudo ./install.sh
```

`down --volumes` deletes the install's mail, its accounts and MailMind's data. The install key in `deploy/install-key`
is kept, and the new install seals its secrets with it.

## How the webmail signs people in

MailMind runs in people mode on an install: `compose.yaml` hands it, beside its public name (`MAILMIND_PUBLIC_NAME`,
`WEBMAIL_NAME`):

| Variable | On an install |
| --- | --- |
| `MAILMIND_SIGN_IN_ISSUER` | `https://<MAIL_NAME>`: Stalwart's public name, which its ID tokens name and people's browsers sign in at. |
| `MAILMIND_SIGN_IN_VIA` | `http://127.0.0.1:8080`: Stalwart's back channel, on the server's loopback, where MailMind asks for discovery, tokens, userinfo and the keys. |
| `MAILMIND_SIGN_IN_CLIENT` | `mailmind-webmail`: the OAuth client the provisioning made, whose secret is sealed (`oauth-client-secret`). |
| `MAILMIND_MAIL_HOST`, `_IMAP_PORT`, `_SMTP_PORT` | From `.env` (above): where each person's mailbox is reached. |

They are the install's alone: no person's App reads them. A browser at `https://webmail.<domain>` is sent to Stalwart's
sign-in page by its public name, and comes back with a code MailMind exchanges on the back channel for the person's
tokens; the person's password never reaches MailMind. At the first sign-in MailMind makes the person a folder, an
encrypted database and keys of their own, and adds their mailbox, at `MAILMIND_MAIL_HOST` on its two ports, where it logs in with the person's token
(OAUTHBEARER, over implicit TLS), never a password. So `MAILMIND_MAIL_HOST` must be a name the mail server's certificate
holds, Let's Encrypt's once it is issued; or `127.0.0.1`, as CI names it, where no certificate can be verified and
none is pinned: Stalwart makes itself a new one at each start while it has none of Let's Encrypt's (and each nightly
backup stops and starts it), and MailMind trusts this machine's loopback there as it does for its back channel to
Stalwart, in the clear on 8080. Each night, and as it starts, MailMind reads Stalwart's accounts with the read-only API key (`stalwart-api-key`)
and closes or removes the people gone from it.

Sessions are kept in MailMind's memory alone, so every restart, an update's among them, signs everyone out, and each
person signs in again: say so to the customer's admin before an update.

## When many people are removed at once

A listing of Stalwart's accounts that leaves out more than one in five of the people MailMind knows (and more than
one) is taken for a fault: that run removes no one, and the watch reports `reconcile_refused`. When the customer's
admin says they meant it, confirm it: `accept_drop_until` in the `install` block of the install home's
`mailmind.config.json` (`/data` in MailMind's container, the `mailmind-data` volume), a day (`YYYY-MM-DD`, UTC)
through which a large drop is taken as real. A day more than a week after a run's is taken as no confirmation. Someone
is removed by two runs on two days, the first marking them absent and a later day's removing them, so name a day two
days ahead or more: the next two nightly runs (about 03:00 UTC) then take the drop, and the people are removed by the
second. Each run reads the file, so nothing is restarted. In `deploy/`:

```bash
docker compose exec -T mailmind cat /data/mailmind.config.json
```

and write it back with `"accept_drop_until": "<day>"` added to its `install` block (made if there is none):

```bash
docker compose exec -T mailmind sh -c 'umask 077 && cat > /data/mailmind.config.json.new &&
  mv /data/mailmind.config.json.new /data/mailmind.config.json' < mailmind.config.json
```

The file holds no secret; delete the copy you edited once it is written back. Take the line out again after the
second night.

## Update

`sudo deploy/install.sh` again. With `MAILMIND_IMAGE=ghcr.io/lanterno/mailmind-server@sha256:<digest>` in
`deploy/.env`, the digest the release's notes print, it pulls that image, which each release publishes
([image.yml](../.github/workflows/image.yml), x86-64); a tag it refuses, so the version it goes back to is the one that
ran. Between two releases of the Mac app, a tag of the webmail's own (`v0.4.1-webmail.1`: the next version's, numbered)
publishes the image with no release, and the workflow run's summary gives its digest. With no `MAILMIND_IMAGE`, it builds
the repo as it stands, so `git pull` first. The image on GitHub's registry starts private
when first published: make it public in the package's settings, or log the server in to `ghcr.io` with a read-only
token. The install key is kept. Stalwart's version is the one `compose.yaml` pins; a new one comes with the repo. From a
new clone of the repo, put the customer's admin's copy of the install key at `deploy/install-key` (owned by user 10001,
mode 0400) first: the script finds the install by the mark it left in Stalwart's volume, and refuses to go on without
the key. Never answer that by setting the install up again, which deletes its mail.

An update needs `deploy/backup.env` ([backup.env.example](../deploy/backup.env.example)), and stops before changing
anything without it. In order, it:

1. backs the install up (`backup.sh`), with the version that runs, and stops if it can't;
2. pulls the new version, or builds it;
3. tries its migrations on a copy of each person's database (`db check-upgrade --all-people`), and stops unless they
   pass, the version before still running;
4. starts it, and gives MailMind two minutes to answer its health check with 200, with no more people whose mail it
   couldn't open than the version before had;
5. if it doesn't, goes back to the version `deploy/.env.previous` names (`.env` as the last install or update that
   came up left it) and ends with 4. If that one doesn't come up either, or can't open mail it opened before, it ends
   with 1 and says how to restore step 1's backup with `restore.sh`;
6. once it came up, asks Caddy for its certificate for the webmail's name, for a minute at most. With none, nobody
   reaches the webmail, so it says where to look and ends with 3, the new version kept: the one before would stand
   behind the same Caddy.

An update that restarts MailMind, going back among them, signs everyone out: they sign in again.

## Backups

Three volumes (`docker volume ls | grep mailmind`): `stalwart-etc` and `stalwart-data` hold the mail and the
accounts, and `mailmind-data` holds MailMind's encrypted databases and sealed secrets. Caddy's two hold only its
certificates, which it asks for again. `deploy/backup.sh` backs the three up with restic, each night once
`deploy/backup.env` is there, to the install's own bucket on Cloudflare R2, encrypted under a password derived from the
install key ([security](security.md#a-webmail-installs-backups)). The install key is the customer's to keep, never
beside a backup.

### The bucket and its token

The bucket is ours, one for each install, in our Cloudflare account, and never shared between installs:

1. In Cloudflare's dashboard, under R2, make a bucket for the install, named as our records name it (never the
   customer's name), with no lifecycle rule: restic decides what goes, and a rule that deletes its files breaks the
   repository. A bucket in the EU jurisdiction has an endpoint of its own, `<account>.eu.r2.cloudflarestorage.com`.
2. Make an R2 API token with **Object Read & Write** on that bucket alone. It shows its access key id and secret once.
3. On the server, `deploy/backup.env` from [backup.env.example](../deploy/backup.env.example): the bucket's S3 URL in
   `RESTIC_REPOSITORY`, the token's id and secret, and the backup's healthchecks.io ping URL (below). Keep it 0600;
   the scripts make it so each time they read it. The token lives there and nowhere else: if the server is lost, we
   make a new one for the restore.

The repository's password is no setting: `backup.sh` derives it from `deploy/install-key` each run. The token alone
opens nothing in the bucket, but it can delete what is there: there is no retention lock yet
([#102](https://github.com/lanterno/mailmind/issues/102)).

### Each night

`mailmind-backup.timer` runs `backup.sh` at 03:15 UTC, give or take half an hour, and a night the server was off for
once it is back. Each run takes a checked snapshot of each person's database while MailMind runs
(`mailmind-server db snapshot --all-people`), stops Stalwart for as long as the copy takes, so its store is copied
standing still (mail from other servers waits and is retried, and mail apps connect again), and backs the three volumes
up, leaving out the live databases the snapshots stand for, logs and temporary files. It keeps 14 daily, 8 weekly and
12 monthly backups, forgets and prunes the rest once a week, and once a month checks the repository and reads a
twentieth of it back. `sudo deploy/backup.sh` runs one by hand; `journalctl -u mailmind-backup.service` says how the
last ones went. An update runs one first, and stops if it fails.

In healthchecks.io (below), the backup's check has a period of a day and a grace of three hours, so a run that comes
late in its half hour and takes a while is not taken for a missed one. A run pings its start, then its end, or its
`/fail` with a fixed code as the body (`backup.sh` lists them). The watch reports `backup_stale` as well, once no
backup has finished in 26 hours.

### Restoring

`sudo deploy/restore.sh [snapshot]` brings the install back from the latest backup, or the one whose id is named (an
update that couldn't go back prints the id of the backup it took). It needs, in a clone of the repo:
`deploy/.env` with the install's names as they were, `deploy/backup.env` (a new token, if the server was lost), and the
customer's admin's copy of the install key at `deploy/install-key`, owned by user 10001, mode 0400; and on a lost
server, `deploy/monitor.env` made again from [monitor.env.example](../deploy/monitor.env.example) with the watch's
ping URL, as the watch stays off without it (once it is there, `sudo deploy/install.sh` switches the watch on). It
goes into fresh volumes only: on a new server, with the names in DNS moved to it first, or on this one after
`docker compose down --volumes` in `deploy/`, which deletes everything since the backup. It puts each person's
snapshot back as their database and checks the next start's migrations on them. The restored Stalwart's allowed list
names the addresses of the server the backup was taken on, so it puts this server's there in their place
(`provision.sh allowed`, with the addresses a first install computes), through the provisioning Stalwart in Stalwart's
recovery mode, which answers on its loopback port alone, with a recovery admin made for that step and removed after it.
Then it starts everything, waits for Stalwart and MailMind to answer, keeps `.env` as `deploy/.env.previous` (the
version the next update goes back to), and switches the nightly backup on, and the watch once `monitor.env` is there.
Mail that came after the backup is not in it. Everyone signs in again. It ends with 0 when restored, 1 when something
it needs is missing or a step failed, 2 when it refuses because the install's volumes are there, and 3 when it is
restored but Caddy shows no certificate for the webmail's name, as on a new server the names in DNS don't point at yet.

### The quarterly restore drill

CI restores a backup on each run (`tests/install/test_backup_drill.py`), but only a restore of a real install's backup
proves that its bucket, its token and the admin's copy of the key fit together. Once a quarter, for each install, our
team restores its latest backup on a scratch server of our own, and records the day and the backup's id:

1. A new Linux server, as [What the server needs](#what-the-server-needs) says, with no name in DNS pointing at it.
   Before anything runs, its firewall refuses everything outgoing to the install's own server (each address
   `mail.<domain>` resolves to) and to ports 25, 465, 587 and `RELAY_PORT` anywhere: the restored MailMind holds each person's
   sealed token and would sync their real mail, and the restored Stalwart would send what its queue held again.
2. A clone of the repo; `deploy/.env` as the install's, but with `MAILMIND_MAIL_HOST=127.0.0.1`, so each person's
   MailMind reaches the restored Stalwart; `deploy/backup.env` with a token made for the drill, and no
   `HC_BACKUP_URL`; no `deploy/monitor.env`, so the scratch server never reports to the install's check; and the
   install key, asked of the customer's admin, which proves their copy is the right one.
3. `sudo deploy/restore.sh`, which must end with 0; then at once `systemctl disable --now mailmind-backup.timer`, so
   the scratch server never backs up into the install's bucket.
4. `curl -s http://127.0.0.1:8721/healthz`: `people_unopened` 0, and `people_open` what the install's own says.
   `docker system df -v` lists the restored volumes' sizes, near the install's own.
5. The server deleted, the key with it, and the drill's token deleted in Cloudflare.

## Monitoring

`deploy/watch.sh` looks at the install every five minutes (`mailmind-watch.timer`, switched on once
`deploy/monitor.env` is there) and reports to healthchecks.io in fixed codes alone, never a person, an address or a
secret: the disk, both certificates, Caddy, Stalwart's IMAP and SMTP, MailMind's health check (its people whose mail
won't sync and a refused reconcile among it), the backup's age, MailMind's panics, and Stalwart's recovery admin left
behind. `watch.sh` lists the codes.

We use hosted healthchecks.io, with two checks for each install in our team's project, each named as our records name
the install, never the customer:

- **The watch**: period 5 minutes, grace 10. Its ping URL goes in `deploy/monitor.env`'s `HC_WATCH_URL`
  ([monitor.env.example](../deploy/monitor.env.example), which also sets the disk's and the certificates'
  thresholds). A watch that finds something pings `/fail` with the codes as the body, which the alert shows; one that
  doesn't run at all lets the check go late.
- **The backup**: as [Each night](#each-night) says; its URL goes in `deploy/backup.env`'s `HC_BACKUP_URL`.

The project's integrations send the alerts to our team. `sudo deploy/status.sh` says, in sentences, what the watch
would report now, and reports it nowhere: it is the customer's admin's too ([admin-guide.md](admin-guide.md)).

## Measuring the pilot

During the first customer's pilot week, `deploy/measure.sh` records what the install costs as its people use it: once
a minute, MailMind's and Stalwart's memory and threads, and how many people have a folder in MailMind's data, into a
CSV of counts alone, nothing of a person's. From the clone of the repo on the server, so that it outlives the SSH
session:

```bash
sudo systemd-run --unit=mailmind-measure "$PWD/deploy/measure.sh"
sudo systemctl stop mailmind-measure            # at the week's end
```

It writes `deploy/measure.csv` (gitignored). `budgets.toml`'s `[webmail]` says what each signed-in person costs on the
fakes; the CSV counts people with data, not people signed in, so it shows the totals on real mail, not that slope.
Those totals set how many people one install holds.
