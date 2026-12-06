# Installing the webmail for a customer

The webmail is sold as a service, but each customer gets an install of its own, and our team sets it up: on the
customer's server for most, on a machine we run for a customer we host. An install is three programs on one Linux
server, as [deploy/compose.yaml](../deploy/compose.yaml) runs them:

- **Stalwart**, the mail server: it sends and receives the customer's mail and holds its people's accounts. The
  customer's admin adds and removes people in its admin page, with no step of ours.
- **MailMind**, the webmail its people read that mail in: `mailmind-server` and its page, in the image
  [deploy/Dockerfile](../deploy/Dockerfile) builds.
- **Caddy**, which holds the certificates for the install's HTTPS names and passes each to the program it is for.

The Mac, iPhone and Android apps reach Stalwart directly, as any mail app does.

The webmail answers at `https://webmail.<customer's domain>` (#97), and every request there answers 401 until people
sign in through Stalwart (#98); the admin's own adding of people (#99) comes after. Until then one person's MailMind is
reached over an SSH tunnel. [Security](security.md#networked-use) says what the internet reaches, and what it doesn't.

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
| `MAILMIND_IMAGE` | Optional: the webmail's image, by its release's tag or digest; left out, the repo is built as it stands. |
| `STALWART_ACME` | Optional, `on` (the default) or `off`: Let's Encrypt's certificate for IMAP and SMTP. CI sets it off. |
| `CADDYFILE` | Optional: the Caddyfile Caddy runs, `./Caddyfile` by default. CI names `./ci/Caddyfile.internal`. |
| `STALWART_PROVISION_PORT` | Optional: the loopback port Stalwart answers on while the install provisions it (18080). |

The script asks for a name `.env` lacks and writes it there. With `INSTALL_NONINTERACTIVE=1` it asks nothing: the two
names with a default take it, and any other missing one stops it, as any missing name does when there is no terminal.
It ends with 0 when the install is ready, 1 when something it needs is missing or failed, 2 when it refuses (below),
and 3 when everything runs but the mail server's certificate isn't issued yet: it says how to look into it.

A first install sets Stalwart up without its setup wizard:

1. The **install key**, made once (`deploy/install-key`, 64 hex digits, readable by MailMind's user alone). MailMind
   seals every secret it keeps with it, its database key first ([security](security.md)). **Hand a copy of the key to
   the customer's admin, for their password manager, and keep none of our own.** Without it, MailMind's data can't be
   opened on another server, nor its backups; the mail itself is Stalwart's and stays readable.
2. Stalwart is provisioned (`deploy/stalwart/provision.sh`): the customer's domain, its admin with Stalwart's built-in
   Admin role, MailMind's OAuth client, a read-only API key for MailMind, and its listeners as the install runs them.
   The addresses the webmail reaches IMAP and SMTP from (loopback, the server's own, and those `MAILMIND_MAIL_HOST`
   resolves to) go on Stalwart's allowed list: every person's mail comes from them, so Stalwart's ban on an address
   with too many failed logins must never fall on them.
   The API key and the OAuth client's secret go straight into MailMind's sealed store (`mailmind-server seal`), never
   into a file.
3. Everything starts as `compose.yaml` runs it, and the script waits, ten minutes at most, for Let's Encrypt's
   certificate on the mail server's IMAP.
4. It shows the customer's admin's address (`admin@<domain>`) and password, **once**: give them to the customer's admin.

The provisioning signs in to Stalwart as a **recovery admin**, which lives only as long as the provisioning does. Its
password is made for the install, and reaches only a Stalwart started for that alone (the `stalwart-provision`
service, bridged, with only its port published on the server's loopback), through `deploy/stalwart-recovery.env`.
Once done the script removes that service and that file, however it ended, and stops unless no container's environment
still names the recovery admin. The Stalwart that runs never has it.

Then, **before anything else**, the customer's admin signs in to Stalwart's admin page, `https://mail.<domain>/admin`,
and turns on two-factor sign-in: the page is public, so the customer's admin reaches it without us. The domain's DNS
records are listed there, under the domain.

Until sign-in comes (#98), one person's MailMind is reached through a tunnel: `ssh -L 8721:127.0.0.1:8721 <server>`,
then http://127.0.0.1:8721, where the person's account is added at the mail server's name, port 993.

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

## Update

`sudo deploy/install.sh` again. With `MAILMIND_IMAGE=ghcr.io/lanterno/mailmind-server:<version>` in `deploy/.env`,
it pulls that image, which each release publishes ([image.yml](../.github/workflows/image.yml), x86-64); without, it
builds the repo as it stands, so `git pull` first. The image on GitHub's registry starts private when first published:
make it public in the package's settings, or log the server in to `ghcr.io` with a read-only token. The install key is
kept. Stalwart's version is the one `compose.yaml` pins; a new one comes with the repo. From a new clone of the repo,
put the customer's admin's copy of the install key at `deploy/install-key` (owned by user 10001, mode 0400) first: the
script finds the install by the mark it left in Stalwart's volume, and refuses to go on without the key. Never answer
that by setting the install up again, which deletes its mail.

## What to back up

Three volumes (`docker volume ls | grep mailmind`): `stalwart-etc` and `stalwart-data` hold the mail and the
accounts, and `mailmind-data` holds MailMind's encrypted database and sealed secrets. Caddy's two hold only its
certificates, which it asks for again. Backups to Cloudflare R2 are
planned. The install key is the customer's to keep, never beside a backup.
