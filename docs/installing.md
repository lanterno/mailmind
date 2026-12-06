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
- Port 25 open outward too: many cloud providers block it until asked.

## Install

```bash
git clone https://github.com/lanterno/mailmind.git && cd mailmind
cp deploy/.env.example deploy/.env      # then fill it in
sudo deploy/install.sh
```

`deploy/.env` is the install's own, never committed; [.env.example](../deploy/.env.example) says what each name is:

| Name | What it is |
| --- | --- |
| `MAIL_DOMAIN` | The customer's mail domain: people's addresses end `@` it. |
| `MAIL_NAME` | Stalwart's name, `mail.<domain>` when left out: IMAP's and SMTP's, its admin page's and its sign-in's. |
| `WEBMAIL_NAME` | The webmail's name, `webmail.<domain>` when left out. |
| `ACME_EMAIL` | Let's Encrypt's contact for the install's certificates: ours, for the expiry notices. |
| `MAILMIND_IMAGE` | Optional: the webmail's image, by the digest its release's notes give (`…@sha256:…`; an update refuses a tag); left out, the repo is built as it stands. |
| `STALWART_ACME` | Optional, `on` (the default) or `off`: Let's Encrypt's certificate for IMAP and SMTP. CI sets it off. |
| `CADDYFILE` | Optional: the Caddyfile Caddy runs, `./Caddyfile` by default. CI names `./ci/Caddyfile.internal`. |
| `STALWART_PROVISION_PORT` | Optional: the loopback port Stalwart answers on while the install provisions it (18080). |
| `MAILMIND_MAIL_HOST` | Optional: where the webmail reaches each person's IMAP and SMTP, `MAIL_NAME` when left out. CI names `127.0.0.1`. |
| `MAILMIND_MAIL_IMAP_PORT` | Optional: its IMAP port, implicit TLS, 993 when left out. |
| `MAILMIND_MAIL_SMTP_PORT` | Optional: its submission port, implicit TLS, 465 when left out. |

The script asks for a name `.env` lacks and writes it there. The mail host and its ports it never asks for: a missing
one takes its default, written to `.env` so what the webmail reaches is there to read. With `INSTALL_NONINTERACTIVE=1`
it asks nothing: the two names with a default take it, and any other missing one stops it, as any missing name does when there is no terminal.
It ends with 0 when the install is ready, 1 when something it needs is missing or failed, 2 when it refuses (below),
and 3 when everything runs but the mail server's certificate isn't issued yet: it says how to look into it.

A first install sets Stalwart up without its setup wizard:

1. The **install key**, made once (`deploy/install-key`, 64 hex digits, readable by MailMind's user alone). MailMind
   seals every secret it keeps with it, its database key first ([security](security.md)). **Hand a copy of the key to
   the customer's admin, for their password manager, and keep none of our own.** The install's backups are encrypted
   under it, Stalwart's mail and accounts as well as MailMind's data: without it nothing can be restored from a backup,
   the mail included, and MailMind's data can't be opened on another server. The mail stays readable only on the
   server that runs now.
2. Stalwart is provisioned (`deploy/stalwart/provision.sh`): the customer's domain, its admin with Stalwart's built-in
   Admin role, MailMind's OAuth client, a read-only API key for MailMind, and its listeners as the install runs them.
   The addresses the webmail reaches IMAP and SMTP from (loopback, the server's own, and those `MAILMIND_MAIL_HOST`
   resolves to) go on Stalwart's allowed list: every person's mail comes from them, so Stalwart's ban on an address
   with too many failed logins must never fall on them.
   The API key and the OAuth client's secret go straight into MailMind's sealed store (`mailmind-server seal`), never
   into a file.
3. Everything starts as `compose.yaml` runs it, and the script waits, ten minutes at most, for Let's Encrypt's
   certificate on the mail server's IMAP.
4. It shows the customer's admin's address (`admin@<domain>`) and password, **once**: give them to the customer's admin,
   with the install key and [admin-guide.md](admin-guide.md).

The provisioning signs in to Stalwart as a **recovery admin**, which lives only as long as the provisioning does. Its
password is made for the install, and reaches only a Stalwart started for that alone (the `stalwart-provision`
service, bridged, with only its port published on the server's loopback), through `deploy/stalwart-recovery.env`.
Once done the script removes that service and that file, however it ended, and stops unless no container's environment
still names the recovery admin. The Stalwart that runs never has it.

Then, **before anything else**, the customer's admin signs in to Stalwart's admin page, `https://mail.<domain>/admin`,
and turns on two-factor sign-in: the page is public, so the customer's admin reaches it without us. The domain's DNS
records are listed there, under the domain.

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
holds, Let's Encrypt's once it is issued; or `127.0.0.1`, where MailMind pins the certificate the server shows, as CI
does. Each night, and as it starts, MailMind reads Stalwart's accounts with the read-only API key (`stalwart-api-key`)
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
ran. Without one, it builds the repo as it stands, so `git pull` first. The image on GitHub's registry starts private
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
   with 1 and says how to restore step 1's backup with `restore.sh`.

An update that restarts MailMind, going back among them, signs everyone out: they sign in again.

## What to back up

Three volumes (`docker volume ls | grep mailmind`): `stalwart-etc` and `stalwart-data` hold the mail and the
accounts, and `mailmind-data` holds MailMind's encrypted database and sealed secrets. Caddy's two hold only its
certificates, which it asks for again. `deploy/backup.sh` backs the three up, nightly once `deploy/backup.env` is
there, encrypted under the install key. The install key is the customer's to keep, never beside a backup.
