# Installing the webmail for a customer

The webmail is sold as a service, but each customer gets an install of its own, and our team sets it up: on the
customer's server for most, on a machine we run for a customer we host. An install is two programs on one Linux
server, as [deploy/compose.yaml](../deploy/compose.yaml) runs them:

- **Stalwart**, the mail server: it sends and receives the customer's mail and holds its people's accounts. The
  customer's admin adds and removes people in its admin page, with no step of ours.
- **MailMind**, the webmail its people read that mail in: `mailmind-server` and its page, in the image
  [deploy/Dockerfile](../deploy/Dockerfile) builds.

The Mac, iPhone and Android apps reach Stalwart directly, as any mail app does.

This is phase 1 of the webmail (#96): one person's MailMind, reached over an SSH tunnel. An HTTPS name (#97),
sign-in through Stalwart for everyone at the customer (#98) and the admin's own adding of people (#99) come next.

## What the server needs

- Linux on x86-64 or ARM64, with [Docker Engine](https://docs.docker.com/engine/install/) and its compose plugin.
- A name for the mail server (`mail.<customer's domain>`) pointing at it, and ports 25, 465, 587, 993 and 443 open to
  the internet. Stalwart's wizard lists the DNS records the domain needs (MX, SPF, DKIM, DMARC) and can add them itself
  for a DNS provider it supports.
- Port 25 open outward too: many cloud providers block it until asked.

## Install

```bash
git clone https://github.com/lanterno/mailmind.git && cd mailmind
sudo deploy/install.sh
```

The script makes the **install key** once (`deploy/install-key`, 64 hex digits, readable by MailMind's user alone),
then starts both programs. MailMind seals every secret it keeps with that key, its database key first
([security](security.md)). **Hand a copy of the key to the customer's admin, for their password manager, and keep none
of our own.** Without it, MailMind's data can't be opened on another server, nor its backups; the mail itself is
Stalwart's and stays readable.

Then Stalwart's setup, from your computer:

1. Get the wizard's one-time password: `docker compose logs stalwart 2>&1 | grep -A8 'bootstrap mode'` (in `deploy/`).
2. Open a tunnel: `ssh -L 8080:127.0.0.1:8080 -L 8721:127.0.0.1:8721 <server>`.
3. Finish the wizard at http://127.0.0.1:8080/admin: the mail server's name and the customer's domain, storage, its
   own account directory, logging to the console, DNS, and a certificate from Let's Encrypt. The last screen shows the
   domain's admin and its password, once: give them to the customer's admin.
4. `docker compose restart stalwart` on the server. Its admin page is then at `https://<mail server's name>/admin`.

And MailMind's: open http://127.0.0.1:8721 through the same tunnel and add the person's account at the mail server's
name, port 993.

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

The three volumes (`docker volume ls | grep mailmind`): `stalwart-etc` and `stalwart-data` hold the mail and the
accounts, and `mailmind-data` holds MailMind's encrypted database and sealed secrets. Backups to Cloudflare R2 are
planned. The install key is the customer's to keep, never beside a backup.
